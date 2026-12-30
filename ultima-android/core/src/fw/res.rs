// Parts follow Android (Apache-2.0), see NOTICE
//! Resource tables read in place: configuration matching, bags, themes, XML.
use crate::dex::{rd16, rd32, rd8};
use crate::mem;
use crate::vm::*;
use crate::zip::Zip;
use std::rc::Rc;

pub const T_NULL: u8 = 0;
pub const T_REF: u8 = 1;
pub const T_ATTR: u8 = 2;
pub const T_STR: u8 = 3;
pub const T_DYNREF: u8 = 7;
pub const T_DYNATTR: u8 = 8;
pub const EMPTY: u32 = 1; // DATA_NULL_EMPTY

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Value { pub ty: u8, pub data: u32 }

// ---- string pools ----
#[derive(Clone, Copy)]
pub struct Pool { d: &'static [u8], pub n: u32, pub nstyle: u32, utf8: bool, strs: usize, styles: usize, hdr: usize }
impl Pool {
    pub fn new(d: &'static [u8]) -> Pool {
        if d.len() < 28 { return Pool { d: &[], n: 0, nstyle: 0, utf8: true, strs: 0, styles: 0, hdr: 28 }; }
        Pool { d, hdr: rd16(d, 2) as usize, n: rd32(d, 8), nstyle: rd32(d, 12), utf8: rd32(d, 16) & 0x100 != 0, strs: rd32(d, 20) as usize, styles: rd32(d, 24) as usize }
    }
    /// Bytes of string `i`; UTF-8 pools only.
    pub fn raw8(&self, i: u32) -> Option<&'static [u8]> {
        if i >= self.n || !self.utf8 { return None; }
        let mut o = self.strs + rd32(self.d, self.hdr + i as usize * 4) as usize;
        mem::at(self.d, o, 4);
        let len = |o: &mut usize| { let mut l = self.d[*o] as usize; *o += 1; if l & 0x80 != 0 { l = (l & 0x7f) << 8 | self.d[*o] as usize; *o += 1; } l };
        len(&mut o);
        let n = len(&mut o);
        mem::at(self.d, o, n);
        Some(&self.d[o..o + n])
    }
    pub fn get16(&self, i: u32) -> Vec<u16> {
        if i >= self.n { return vec![]; }
        let mut o = self.strs + rd32(self.d, self.hdr + i as usize * 4) as usize;
        let mut n = rd16(self.d, o) as usize;
        o += 2;
        if n & 0x8000 != 0 { n = (n & 0x7fff) << 16 | rd16(self.d, o) as usize; o += 2; }
        (0..n).map(|k| rd16(self.d, o + k * 2)).collect()
    }
    pub fn get(&self, i: u32) -> String { match self.raw8(i) { Some(b) => String::from_utf8_lossy(b).into_owned(), None => String::from_utf16_lossy(&self.get16(i)) } }
    pub fn eq(&self, i: u32, s: &str) -> bool { match self.raw8(i) { Some(b) => b == s.as_bytes(), None => i < self.n && self.get16(i).iter().copied().eq(s.encode_utf16()) } }
    pub fn find(&self, s: &str) -> Option<u32> { (0..self.n).find(|&i| self.eq(i, s)) }
    pub fn java(&self, vm: &mut Vm, i: u32) -> u32 {
        if i >= self.n { return 0; }
        match self.raw8(i) {
            // AAPT writes 3-byte surrogates now and then
            Some(b) => vm.str_mutf8(b),
            None => { let v = self.get16(i); vm.str_utf16(&v) }
        }
    }
    pub fn style(&self, i: u32) -> Vec<i32> {
        let mut v = vec![];
        if i >= self.nstyle { return v; }
        let mut o = self.styles + rd32(self.d, self.hdr + (self.n + i) as usize * 4) as usize;
        while rd32(self.d, o) != 0xffff_ffff { for k in 0..3 { v.push(rd32(self.d, o + k * 4) as i32); } o += 12; }
        v
    }
}

// ---- configurations ----
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Config {
    pub mcc: u16, pub mnc: u16, pub lang: [u8; 2], pub country: [u8; 2], pub orient: u8, pub touch: u8, pub density: u16,
    pub kbd: u8, pub nav: u8, pub iflags: u8, pub sw: u16, pub sh: u16, pub sdk: u16, pub layout: u8, pub uimode: u8,
    pub smallest: u16, pub wdp: u16, pub hdp: u16, pub script: [u8; 4], pub variant: [u8; 8], pub layout2: u8, pub color: u8,
}
/// "fil" and "tl" are one language.
const FILIPINO: [[u8; 2]; 2] = [[0xad, 0x05], *b"tl"];
/// Regions of three digits, as a table has them: Latin America, the world, Europe
const LATIN: [u8; 2] = digits(*b"419"); const WORLD: [u8; 2] = digits(*b"001"); const EUROPE: [u8; 2] = digits(*b"150");
pub const fn digits(b: [u8; 3]) -> [u8; 2] { let (x, y, z) = (b[0] - b'0', b[1] - b'0', b[2] - b'0'); [0x80 | z << 2 | y >> 3, y << 5 | x] }
/// The English of this region is nearer to that of the United States than to the one of the rest of the world.
fn american(c: [u8; 2]) -> bool { c == [0, 0] || matches!(&c, b"US" | b"AS" | b"GU" | b"MH" | b"MP" | b"PR" | b"UM" | b"VI" | b"BI") }
/// The region whose words are used where this one has none of its own, as CLDR has it; none: those of the language
fn above(lang: &[u8; 2], script: &[u8; 4], c: [u8; 2]) -> [u8; 2] {
    match (lang, &c) {
        (_, b"\0\0") => [0, 0],
        (b"en", _) if c == WORLD || american(c) => [0, 0], (b"en", b"AT" | b"BE" | b"CH" | b"DE" | b"DK" | b"FI" | b"NL" | b"SE" | b"SI") => EUROPE, (b"en", _) => WORLD,
        (b"es", b"ES" | b"EA" | b"IC" | b"GQ" | b"PH") => [0, 0], (b"es", _) if c != LATIN => LATIN,
        (b"pt", b"BR" | b"PT") => [0, 0], (b"pt", _) => *b"PT",
        (b"zh", b"MO") if script == b"Hant" => *b"HK",
        _ => [0, 0],
    }
}
/// How far the words of a region are from those that `r` asks for: how many steps up from there, and then down again
fn near(r: &Config, c: [u8; 2]) -> u32 {
    let s = r.letters();
    let way = |mut c: [u8; 2]| { let mut v = vec![c]; while c != [0, 0] { c = above(&r.lang, &s, c); v.push(c); } v };
    // words for Mexico and for Spanish in the United States are made for all of America
    let was = c;
    let c = if &r.lang == b"es" && matches!(&c, b"US" | b"MX") && c != r.country { LATIN } else { c };
    let (a, b) = (way(r.country), way(c));
    // of regions that are equally far the one that most people mean by the language comes first
    let main = match (&r.lang, &was) { (b"es", _) if was == LATIN => 0, (b"en", b"GB") | (b"pt", b"BR") | (b"de", b"DE") | (b"fr", b"FR") | (b"es", b"ES") | (b"it", b"IT") | (b"nl", b"NL") | (b"sv", b"SE") => 0, _ => 1 };
    a.iter().enumerate().find_map(|(i, x)| Some(i + b.iter().position(|y| y == x)?)).unwrap_or(9) as u32 * 2 + main
}
impl Config {
    pub fn read(d: &[u8], o: usize) -> Config {
        let n = rd32(d, o) as usize;
        let mut b = [0u8; 64];
        let k = n.min(64).min(d.len() - o);
        mem::at(d, o, k);
        b[..k].copy_from_slice(&d[o..o + k]);
        Config {
            mcc: rd16(&b, 4), mnc: rd16(&b, 6), lang: [b[8], b[9]], country: [b[10], b[11]], orient: b[12], touch: b[13], density: rd16(&b, 14),
            kbd: b[16], nav: b[17], iflags: b[18], sw: rd16(&b, 20), sh: rd16(&b, 22), sdk: rd16(&b, 24), layout: b[28], uimode: b[29], smallest: rd16(&b, 30),
            wdp: rd16(&b, 32), hdp: rd16(&b, 34), script: b[36..40].try_into().unwrap(), variant: b[40..48].try_into().unwrap(), layout2: b[48], color: b[49],
        }
    }
    /// The script, or that in which the language is written there if nobody says which one (none for languages of three letters)
    fn letters(&self) -> [u8; 4] {
        if self.script[0] != 0 { return self.script; }
        *match (&self.lang, &self.country) {
            (_, b"PK") if &self.lang == b"pa" => b"Arab", (b"zh", b"TW" | b"HK" | b"MO") => b"Hant", (b"zh", _) => b"Hans", (b"ja", _) => b"Jpan", (b"ko", _) => b"Kore",
            (b"ar" | b"fa" | b"ur" | b"ps" | b"sd" | b"ug", _) => b"Arab", (b"ru" | b"uk" | b"bg" | b"sr" | b"mk" | b"be" | b"kk" | b"ky" | b"mn" | b"tg" | b"tt", _) => b"Cyrl",
            (b"he" | b"iw" | b"yi" | b"ji", _) => b"Hebr", (b"el", _) => b"Grek", (b"hi" | b"mr" | b"ne" | b"sa", _) => b"Deva", (b"bn" | b"as", _) => b"Beng", (b"ta", _) => b"Taml", (b"te", _) => b"Telu",
            (b"th", _) => b"Thai", (b"ka", _) => b"Geor", (b"hy", _) => b"Armn", (b"km", _) => b"Khmr", (b"lo", _) => b"Laoo", (b"my", _) => b"Mymr", (b"si", _) => b"Sinh", (b"gu", _) => b"Gujr",
            (b"kn", _) => b"Knda", (b"ml", _) => b"Mlym", (b"pa", _) => b"Guru", (b"or", _) => b"Orya", (b"am" | b"ti", _) => b"Ethi", (b"bo" | b"dz", _) => b"Tibt", (b"dv", _) => b"Thaa",
            (l, _) if l[0].is_ascii_lowercase() => b"Latn", _ => b"\0\0\0\0",
        }
    }
    /// Can a resource with this configuration be used for `s`?
    pub fn matches(&self, s: &Config) -> bool {
        if (self.mcc != 0 && self.mcc != s.mcc) || (self.mnc != 0 && self.mnc != s.mnc) { return false; }
        if self.lang != [0, 0] {
            if self.lang != s.lang && !(FILIPINO.contains(&self.lang) && FILIPINO.contains(&s.lang)) { return false; }
            // English in the letters of Shaw is not for somebody who asked for English. In the same letters another region is better than none; which one is the best, `better` says.
            let (a, b) = (self.letters(), s.letters());
            if a[0] != 0 && b[0] != 0 { if a != b { return false; } } else if self.country != [0, 0] && self.country != s.country { return false; }
        }
        let m = |a: u8, b: u8, k: u8| a & k != 0 && a & k != b & k;
        if m(self.layout, s.layout, 0xc0) { return false; }
        if self.layout & 15 != 0 && self.layout & 15 > s.layout & 15 { return false; }
        if m(self.layout, s.layout, 0x30) || m(self.uimode, s.uimode, 15) || m(self.uimode, s.uimode, 0x30) { return false; }
        if self.smallest != 0 && self.smallest > s.smallest { return false; }
        if m(self.layout2, s.layout2, 3) || m(self.color, s.color, 3) || m(self.color, s.color, 12) { return false; }
        if (self.wdp != 0 && self.wdp > s.wdp) || (self.hdp != 0 && self.hdp > s.hdp) { return false; }
        if self.orient != 0 && self.orient != s.orient { return false; }
        if self.touch != 0 && self.touch != s.touch { return false; }
        let (k, sk) = (self.iflags & 3, s.iflags & 3);
        if k != 0 && k != sk && !(k == 1 && sk == 3) { return false; }
        if m(self.iflags, s.iflags, 12) || (self.kbd != 0 && self.kbd != s.kbd) || (self.nav != 0 && self.nav != s.nav) { return false; }
        if self.sw != 0 && (self.sw > s.sw || self.sh > s.sh) { return false; }
        self.sdk == 0 || self.sdk <= s.sdk
    }
    /// Both match `r`: is `self` the better choice?
    pub fn better(&self, o: &Config, r: &Config) -> bool {
        macro_rules! spec { ($a:expr, $b:expr) => { if ($a != 0) != ($b != 0) { return $a != 0; } } }
        spec!(self.mcc, o.mcc);
        spec!(self.mnc, o.mnc);
        if r.lang[0] != 0 {
            // those without a language are mostly in the English of the United States
            if (self.lang[0] != 0) != (o.lang[0] != 0) {
                let mine = self.lang[0] != 0;
                let there = if mine { self.country } else { o.country };
                if &r.lang != b"en" || r.country == [0, 0] { return mine; }
                return if &r.country == b"US" { matches!(&there, b"US" | b"\0\0") == mine } else if american(r.country) { american(there) == mine } else { mine };
            }
            if self.lang[0] != 0 && self.country != o.country { let d = |c: &Config| near(r, c.country); let (a, b) = (d(self), d(o)); return if a != b { a < b } else { self.country < o.country }; }
            if self.lang != o.lang { return self.lang == r.lang; }
        }
        spec!(self.script[0], o.script[0]);
        spec!(self.variant[0], o.variant[0]);
        spec!(self.layout & 0xc0, o.layout & 0xc0);
        if self.smallest != o.smallest { return self.smallest > o.smallest; }
        if self.wdp != 0 || self.hdp != 0 || o.wdp != 0 || o.hdp != 0 {
            let d = |c: &Config| (if c.wdp != 0 { r.wdp as i32 - c.wdp as i32 } else { r.wdp as i32 }) + (if c.hdp != 0 { r.hdp as i32 - c.hdp as i32 } else { r.hdp as i32 });
            if d(self) != d(o) { return d(self) < d(o); }
        }
        let (a, b) = (self.layout & 15, o.layout & 15);
        if a != b { let (fa, fb) = if r.layout & 15 >= 2 { (a.max(if a == 0 { 2 } else { a }), if b == 0 { 2 } else { b }) } else { (a, b) }; return if fa == fb { a != 0 } else { fa > fb }; }
        spec!(self.layout & 0x30, o.layout & 0x30);
        spec!(self.layout2 & 3, o.layout2 & 3);
        spec!(self.color & 3, o.color & 3);
        spec!(self.color & 12, o.color & 12);
        spec!(self.orient, o.orient);
        spec!(self.uimode & 15, o.uimode & 15);
        spec!(self.uimode & 0x30, o.uimode & 0x30);
        if self.density != o.density {
            // default counts as mdpi; "any" beats everything
            let t = if self.density == 0 { 160 } else { self.density as i32 };
            let u = if o.density == 0 { 160 } else { o.density as i32 };
            if t == 0xfffe { return true; }
            if u == 0xfffe { return false; }
            let q = if r.density == 0 || r.density == 0xfffe { 160 } else { r.density as i32 };
            let (mut h, mut l, mut bigger) = (t, u, true);
            if l > h { std::mem::swap(&mut h, &mut l); bigger = false; }
            if q >= h { return bigger; }
            if l >= q { return !bigger; }
            return if (2 * l - q) * h > q * q { !bigger } else { bigger };
        }
        spec!(self.touch, o.touch);
        let (k, l) = (self.iflags & 3, o.iflags & 3);
        if k != l { if k == 0 { return false; } if l == 0 { return true; } if k == r.iflags & 3 { return true; } if l == r.iflags & 3 { return false; } }
        spec!(self.iflags & 12, o.iflags & 12);
        spec!(self.kbd, o.kbd);
        spec!(self.nav, o.nav);
        if self.sw != o.sw || self.sh != o.sh { return self.sw as u32 * self.sh as u32 > o.sw as u32 * o.sh as u32; }
        self.sdk > o.sdk
    }
}

// ---- tables ----
struct TypeChunk { off: u32, cfg: Config }
pub struct Type { spec: u32, chunks: Vec<TypeChunk> }
pub struct Package { pub id: u8, pub name: String, pub types: Pool, pub keys: Pool, pub typ: Vec<Type>, pub libs: Vec<(u8, String)> }
/// One APK: its zip directory and its resource table.
pub struct Apk { pub zip: Rc<Zip>, pub d: &'static [u8], pub pool: Pool, pub pkgs: Vec<Package>, pub path: String, pub flags: u32 }

/// The flag for those of a ResourcesLoader
const LOADER: u32 = 4;
const FRAMEWORK: &str = "/framework-res.apk";
/// The framework's own table has its words in English and Indonesian.
fn own(lang: &[u8]) -> bool { matches!(lang, b"\0\0" | b"en" | b"in" | b"id") }
impl Apk {
    pub fn load(vm: &mut Vm, path: &str, flags: u32) -> Option<Rc<Apk>> {
        let zip = Rc::new(Zip::open(vm, path)?);
        if path.ends_with(FRAMEWORK) && vm.props.iter().any(|p| p.0 == "tinydroid.locales" && !p.1.split(',').all(|l| own(l.split('-').next().unwrap_or("").as_bytes()))) { if let Some(x) = Apk::every(vm, &zip, path, flags) { return Some(x); } }
        let d: &'static [u8] = match zip.entry("resources.arsc") {
            Some(e) if e.method == 0 => zip.raw(&e),
            Some(_) => crate::fw::inflate_cached(vm, &zip, "resources.arsc")?,
            None => &[],
        };
        Some(Rc::new(Apk::parse(zip, d, path, flags)))
    }
    /// The framework with its words in all languages, from a second table that has the same numbers for everything (tools/words.py)
    fn every(vm: &mut Vm, zip: &Rc<Zip>, path: &str, flags: u32) -> Option<Rc<Apk>> {
        if vm.ext.fw.words.is_none() { let d = vm.ext.files.map_file("/system/framework/words.arsc")?; vm.ext.fw.words = Some(Rc::new(Apk::parse(zip.clone(), d, path, flags))); }
        vm.ext.fw.words.clone()
    }
    /// An app may choose another language for itself than the device speaks, and gets Android's words in it, too.
    pub fn speak(vm: &mut Vm, apks: &mut [Rc<Apk>], c: &Config) {
        if own(&c.lang) { return; }
        for x in apks { if x.path.ends_with(FRAMEWORK) { if let Some(y) = Apk::every(vm, &x.zip, &x.path, x.flags) { *x = y; } } }
    }
    /// What a ResourcesLoader brings: an archive, or only a table, which may be empty
    pub fn made(d: &'static [u8], table: bool, path: &str, flags: u32) -> Option<Apk> {
        if !table { let zip = Zip::parse(d, path)?; let t = match zip.entry("resources.arsc") { Some(e) if e.method == 0 => zip.raw(&e), Some(_) => return None, None => &[] }; return Some(Apk::parse(Rc::new(zip), t, path, flags)); }
        if !d.is_empty() && (d.len() < 12 || rd16(d, 0) != 2 || rd32(d, 4) as usize > d.len()) { return None; }
        Some(Apk::parse(Rc::new(Zip::none(path)), d, path, flags))
    }
    fn parse(zip: Rc<Zip>, d: &'static [u8], path: &str, flags: u32) -> Apk {
        let mut a = Apk { zip, d, pool: Pool::new(&[]), pkgs: vec![], path: path.into(), flags };
        if d.len() < 12 { return a; }
        let mut o = rd16(d, 2) as usize;
        let end = (rd32(d, 4) as usize).min(d.len());
        while o + 8 <= end {
            let (t, sz) = (rd16(d, o), rd32(d, o + 4) as usize);
            if sz < 8 { break; }
            match t { 1 => a.pool = Pool::new(&d[o..]), 0x200 => a.pkgs.push(Self::package(d, o, sz)), _ => {} }
            o += sz;
        }
        a
    }
    fn package(d: &'static [u8], p: usize, sz: usize) -> Package {
        let hs = rd16(d, p + 2) as usize;
        let name: Vec<u16> = (0..128).map(|i| rd16(d, p + 12 + i * 2)).take_while(|c| *c != 0).collect();
        let (ts, ks) = (rd32(d, p + 268) as usize, rd32(d, p + 276) as usize);
        let mut k = Package { id: rd32(d, p + 8) as u8, name: String::from_utf16_lossy(&name), types: Pool::new(&d[p + ts..]), keys: Pool::new(&d[p + ks..]), typ: vec![], libs: vec![] };
        let mut o = p + hs;
        while o + 8 <= p + sz {
            let (t, cs) = (rd16(d, o), rd32(d, o + 4) as usize);
            if cs < 8 { break; }
            match t {
                0x202 | 0x201 => {
                    let id = rd8(d, o + 8) as usize;
                    if id == 0 { o += cs; continue; }
                    while k.typ.len() < id { k.typ.push(Type { spec: 0, chunks: vec![] }); }
                    if t == 0x202 { k.typ[id - 1].spec = o as u32; } else { k.typ[id - 1].chunks.push(TypeChunk { off: o as u32, cfg: Config::read(d, o + 20) }); }
                }
                0x203 => { let n = rd32(d, o + 8); for i in 0..n as usize { let q = o + 12 + i * 260; let s: Vec<u16> = (0..128).map(|i| rd16(d, q + 4 + i * 2)).take_while(|c| *c != 0).collect(); k.libs.push((rd32(d, q) as u8, String::from_utf16_lossy(&s))); } }
                _ => {}
            }
            o += cs;
        }
        k.typ.iter_mut().for_each(|t| t.chunks.shrink_to_fit());
        k
    }
    /// Offset of entry `e` inside a type chunk.
    fn entry(&self, c: usize, e: u32) -> Option<usize> {
        let d = self.d;
        let (fl, n, start, hs) = (rd8(d, c + 9), rd32(d, c + 12), rd32(d, c + 16) as usize, rd16(d, c + 2) as usize);
        if fl & 1 != 0 {
            let (mut lo, mut hi) = (0, n);
            while lo < hi { let m = (lo + hi) / 2; let k = rd16(d, c + hs + m as usize * 4) as u32; if k == e { return Some(c + start + rd16(d, c + hs + m as usize * 4 + 2) as usize * 4); } if k < e { lo = m + 1 } else { hi = m } }
            return None;
        }
        if e >= n { return None; }
        let o = if fl & 2 != 0 { let v = rd16(d, c + hs + e as usize * 2); if v == 0xffff { return None; } v as usize * 4 } else { let v = rd32(d, c + hs + e as usize * 4); if v == 0xffff_ffff { return None; } v as usize };
        Some(c + start + o)
    }
}

#[derive(Clone)]
pub struct BagItem { pub key: u32, pub val: Value, pub style: u32, pub cookie: i32 }
pub struct Bag { pub flags: u32, pub items: Vec<BagItem> }
/// Bags with more entries than this are not kept, except for the last one.
const LARGE: usize = 96;

pub struct Found { pub cookie: i32, pub entry: usize, pub cfg: Config, pub flags: u32, pkg: usize }

#[derive(Default)]
pub struct Assets { pub apks: Vec<Rc<Apk>>, pub cfg: Config, bags: Map<u32, Rc<Bag>>, /* the last large one */ large: Option<(u32, Rc<Bag>)>, best: Map<u32, (i32, u32, u32)>, /* id -> cookie, entry offset, chunk */ dynids: Vec<(String, u8)>, pub last: u32 }

impl Assets {
    pub fn set_apks(&mut self, v: Vec<Rc<Apk>>) {
        self.apks = v;
        self.dynids.clear();
        let mut next = 2;
        for a in &self.apks { for p in &a.pkgs { let id = if p.id == 0 { next += 1; next - 1 } else { p.id }; if !self.dynids.iter().any(|x| x.0 == p.name) { self.dynids.push((p.name.clone(), id)); } } }
        self.invalidate();
    }
    pub fn invalidate(&mut self) { self.bags.clear(); self.large = None; self.best.clear(); }
    fn assigned(&self, p: &Package) -> u8 { if p.id != 0 { p.id } else { self.dynids.iter().find(|x| x.0 == p.name).map_or(0, |x| x.1) } }
    /// Map a package id used inside `p` to the runtime id.
    fn fix(&self, cookie: i32, pkg: usize, id: u32) -> u32 {
        let k = (id >> 24) as u8;
        if k == 1 || k == 0x7f { return id; }
        let p = &self.apks[cookie as usize].pkgs[pkg];
        if k == 0 { return id & 0xff_ffff | (self.assigned(p) as u32) << 24; }
        if let Some(l) = p.libs.iter().find(|l| l.0 == k) { if let Some(x) = self.dynids.iter().find(|x| x.0 == l.1) { return id & 0xff_ffff | (x.1 as u32) << 24; } }
        id
    }
    pub fn find(&mut self, id: u32, density: u16) -> Option<Found> {
        if density == 0 {
            if let Some(&(c, e, ch)) = self.best.get(&id) {
                if c < 0 { return None; }
                let a = &self.apks[c as usize];
                return Some(Found { cookie: c, entry: e as usize, cfg: Config::read(a.d, ch as usize + 20), flags: self.flags_of(id), pkg: self.pkg_index(c, id) });
            }
        }
        let (pk, ty, en) = ((id >> 24) as u8, (id >> 16 & 0xff) as usize, id & 0xffff);
        if ty == 0 { return None; }
        let mut want = self.cfg;
        if density != 0 { want.density = density; }
        let mut best: Option<(i32, usize, Config, u32, usize)> = None;
        for (ci, a) in self.apks.iter().enumerate() {
            for (pi, p) in a.pkgs.iter().enumerate() {
                if self.assigned(p) != pk { continue; }
                let t = match p.typ.get(ty - 1) { Some(t) => t, None => continue };
                for c in &t.chunks {
                    if !c.cfg.matches(&want) { continue; }
                    // what the app has loaded itself comes last, and takes the place of a value that is made for the same devices
                    if let Some(b) = &best { if !c.cfg.better(&b.2, &want) && !(a.flags & LOADER != 0 && c.cfg == b.2) { continue; } }
                    if let Some(e) = a.entry(c.off as usize, en) { best = Some((ci as i32, e, c.cfg, c.off, pi)); }
                }
            }
        }
        if density == 0 { if self.best.len() > 4096 { self.best.clear(); } self.best.insert(id, best.as_ref().map_or((-1, 0, 0), |b| (b.0, b.1 as u32, b.3))); }
        best.map(|b| Found { cookie: b.0, entry: b.1, cfg: b.2, flags: self.flags_of(id), pkg: b.4 })
    }
    fn pkg_index(&self, c: i32, id: u32) -> usize { self.apks[c as usize].pkgs.iter().position(|p| self.assigned(p) == (id >> 24) as u8).unwrap_or(0) }
    fn flags_of(&self, id: u32) -> u32 {
        let mut f = 0;
        for a in &self.apks { for p in &a.pkgs { if self.assigned(p) == (id >> 24) as u8 { if let Some(t) = p.typ.get((id >> 16 & 0xff) as usize - 1) { if t.spec != 0 { let s = t.spec as usize; if (id & 0xffff) < rd32(a.d, s + 12) { f |= rd32(a.d, s + rd16(a.d, s + 2) as usize + (id & 0xffff) as usize * 4); } } } } } }
        f
    }
    fn val(&self, c: i32, pkg: usize, ty: u8, data: u32) -> Value {
        match ty {
            T_DYNREF => Value { ty: T_REF, data: self.fix(c, pkg, data) },
            T_DYNATTR => Value { ty: T_ATTR, data: self.fix(c, pkg, data) },
            T_REF | T_ATTR => Value { ty, data: if data == 0 { 0 } else { self.fix(c, pkg, data) } },
            _ => Value { ty, data },
        }
    }
    /// (value, found). A complex entry yields a reference to itself.
    pub fn get(&mut self, id: u32, density: u16) -> Option<(Value, Found)> {
        let f = self.find(id, density)?;
        let d = self.apks[f.cookie as usize].d;
        let fl = rd16(d, f.entry + 2);
        if fl & 8 != 0 { let v = self.val(f.cookie, f.pkg, (fl >> 8) as u8, rd32(d, f.entry + 4)); return Some((v, f)); }
        if fl & 1 != 0 { return Some((Value { ty: T_REF, data: id }, f)); }
        let o = f.entry + rd16(d, f.entry) as usize;
        Some((self.val(f.cookie, f.pkg, rd8(d, o + 3), rd32(d, o + 4)), f))
    }
    /// Follow references. Returns the cookie of the final value.
    pub fn resolve(&mut self, mut cookie: i32, v: &mut Value, density: &mut u16, flags: &mut u32, last: &mut u32) -> i32 {
        for _ in 0..20 {
            if v.ty != T_REF || v.data == 0 { return cookie; }
            *last = v.data;
            match self.get(v.data, 0) {
                None => return cookie,
                Some((n, f)) => {
                    *flags |= f.flags;
                    cookie = f.cookie;
                    *density = f.cfg.density;
                    if n == *v { return cookie; } // a bag
                    *v = n;
                }
            }
        }
        cookie
    }
    pub fn bag(&mut self, id: u32) -> Option<Rc<Bag>> { self.bag2(id, &mut vec![]) }
    fn bag2(&mut self, id: u32, seen: &mut Vec<u32>) -> Option<Rc<Bag>> {
        if let Some(b) = self.bags.get(&id) { return Some(b.clone()); }
        if let Some((i, b)) = &self.large { if *i == id { return Some(b.clone()); } }
        if seen.contains(&id) { return None; }
        seen.push(id);
        let f = self.find(id, 0)?;
        let d = self.apks[f.cookie as usize].d;
        if rd16(d, f.entry + 2) & 1 == 0 { return None; }
        let parent = self.fix(f.cookie, f.pkg, rd32(d, f.entry + 8));
        let n = rd32(d, f.entry + 12) as usize;
        let mut o = f.entry + rd16(d, f.entry) as usize;
        let mut mine: Vec<BagItem> = Vec::with_capacity(n);
        for _ in 0..n {
            let mut key = rd32(d, o);
            if key >> 24 != 0 && key & 0xff0000 != 0 || key >> 24 == 0x7f { key = self.fix(f.cookie, f.pkg, key); }
            mine.push(BagItem { key, val: self.val(f.cookie, f.pkg, rd8(d, o + 7), rd32(d, o + 8)), style: id, cookie: f.cookie });
            o += 4 + rd16(d, o + 4) as usize;
        }
        mine.sort_by_key(|b| b.key);
        let mut flags = f.flags;
        let items = if parent & 0xff0000 != 0 {
            match self.bag2(parent, seen) {
                None => mine,
                Some(p) => {
                    flags |= p.flags;
                    let mut r = Vec::with_capacity(mine.len() + p.items.len());
                    let (mut i, mut j) = (0, 0);
                    while i < mine.len() || j < p.items.len() {
                        let a = mine.get(i).map_or(u64::MAX, |x| x.key as u64);
                        let b = p.items.get(j).map_or(u64::MAX, |x| x.key as u64);
                        if a <= b { if mine[i].val.ty != T_NULL || mine[i].val.data == EMPTY { r.push(mine[i].clone()); } i += 1; if a == b { j += 1; } } else { r.push(p.items[j].clone()); j += 1; }
                    }
                    r.shrink_to_fit();
                    r
                }
            }
        } else { mine };
        let b = Rc::new(Bag { flags, items });
        // A theme goes on from a dozen others, and what each of them makes of it are hundreds of entries. They are asked for when the theme is, and it is applied once.
        if b.items.len() > LARGE { self.large = Some((id, b.clone())); return Some(b); }
        if self.bags.len() > 512 { self.bags.clear(); }
        self.bags.insert(id, b.clone());
        Some(b)
    }
    pub fn name(&self, id: u32) -> Option<(String, String, String)> {
        let ty = (id >> 16 & 0xff) as usize;
        if ty == 0 { return None; }
        for a in &self.apks { for p in &a.pkgs {
            if self.assigned(p) != (id >> 24) as u8 { continue; }
            if let Some(t) = p.typ.get(ty - 1) { for c in &t.chunks { if let Some(e) = a.entry(c.off as usize, id & 0xffff) {
                let k = if rd16(a.d, e + 2) & 8 != 0 { rd16(a.d, e) as u32 } else { rd32(a.d, e + 4) };
                return Some((p.name.clone(), p.types.get(ty as u32 - 1), p.keys.get(k)));
            } } }
        } }
        None
    }
    pub fn ident(&self, name: &str, ty: &str, pkg: &str) -> u32 {
        for a in &self.apks { for p in &a.pkgs {
            if p.name != pkg { continue; }
            let k = match p.keys.find(name) { Some(k) => k, None => continue };
            let types: Vec<u32> = if ty.is_empty() { (0..p.types.n).collect() } else { p.types.find(ty).into_iter().collect() };
            for t in types {
                let tt = match p.typ.get(t as usize) { Some(t) => t, None => continue };
                for c in &tt.chunks {
                    let n = rd32(a.d, c.off as usize + 12);
                    let sparse = a.d[c.off as usize + 9] & 1 != 0;
                    for i in 0..n {
                        let e = if sparse { rd16(a.d, c.off as usize + rd16(a.d, c.off as usize + 2) as usize + i as usize * 4) as u32 } else { i };
                        if let Some(o) = a.entry(c.off as usize, e) { let kk = if rd16(a.d, o + 2) & 8 != 0 { rd16(a.d, o) as u32 } else { rd32(a.d, o + 4) }; if kk == k { return (self.assigned(p) as u32) << 24 | (t + 1) << 16 | e; } }
                    }
                }
            }
        } }
        0
    }
    pub fn locales(&self, exclude_system: bool) -> Vec<String> {
        let mut v = std::collections::BTreeSet::new();
        for a in &self.apks { if exclude_system && a.flags & 1 != 0 { continue; } for p in &a.pkgs { for t in &p.typ { for c in &t.chunks {
            if c.cfg.lang[0] == 0 { continue; }
            // what has three letters or digits is packed into two bytes
            let full = |b: [u8; 2], a: u8| if b[0] & 0x80 == 0 { b.iter().map(|b| *b as char).collect::<String>() } else { [b[1] & 31, (b[1] >> 5) | (b[0] & 3) << 3, b[0] >> 2 & 31].iter().map(|c| (c + a) as char).collect() };
            let mut s = if FILIPINO.contains(&c.cfg.lang) { "fil".into() } else { full(c.cfg.lang, b'a') };
            if c.cfg.script[0] != 0 { s.push('-'); s.push_str(&String::from_utf8_lossy(&c.cfg.script)); }
            if c.cfg.country[0] != 0 { s.push('-'); s.push_str(&full(c.cfg.country, b'0')); }
            v.insert(s);
        } } } }
        v.into_iter().collect()
    }
}

// ---- themes ----
#[derive(Clone, Copy, PartialEq)]
struct ThemeItem { val: Value, cookie: i32, flags: u32 }
/// Every window, dialog and view with a style of its own has a copy of the theme of the app, a thousand attributes and more, and changes a few of them.
/// So what a theme says is made of layers: only the last one is its own, the copies share those below.
#[derive(Default)]
struct Layer { below: Option<Rc<Layer>>, own: Map<u32, ThemeItem>, /* so many are below */ deep: u32 }
impl Layer {
    fn get(&self, id: u32) -> Option<&ThemeItem> { let mut l = self; loop { if let Some(e) = l.own.get(&id) { return Some(e); } l = l.below.as_deref()?; } }
}
#[derive(Default)]
pub struct Theme { pub am: usize, top: Layer, pub flags: u32 }
impl Theme {
    pub fn new(am: usize) -> Theme { Theme { am, ..Default::default() } }
    pub fn assets(&self) -> &'static mut Assets { unsafe { &mut *(self.am as *mut Assets) } }
    pub fn clear(&mut self) { self.top = Layer::default(); self.flags = 0; }
    /// Say the same as `t`, which has nothing of its own afterwards
    pub fn copy(&mut self, t: &mut Theme) {
        if !t.top.own.is_empty() {
            let mut l = std::mem::take(&mut t.top);
            // whoever is asked goes through all of them: few, and each much smaller than the one below
            while let Some(b) = l.below.as_ref().filter(|b| l.deep > 3 || l.own.len() * 2 > b.own.len()).cloned() {
                for (k, v) in &b.own { l.own.entry(*k).or_insert(*v); }
                (l.below, l.deep) = (b.below.clone(), b.deep);
            }
            l.own.shrink_to_fit();
            t.top.deep = l.deep + 1;
            t.top.below = Some(Rc::new(l));
        }
        self.top = Layer { below: t.top.below.clone(), own: Map::default(), deep: t.top.deep };
        self.flags = t.flags;
    }
    pub fn apply(&mut self, id: u32, force: bool) {
        let b = match self.assets().bag(id) { Some(b) => b, None => return };
        self.flags |= b.flags;
        for i in &b.items {
            if i.key >> 16 & 0xff == 0 { continue; }
            let undef = i.val.ty == T_NULL && i.val.data != EMPTY;
            if undef && !force { continue; }
            let old = self.top.get(i.key).copied();
            if old.is_some_and(|e| !force && !(e.val.ty == T_NULL && e.val.data != EMPTY)) { continue; }
            let new = ThemeItem { val: i.val, cookie: i.cookie, flags: old.map_or(0, |e| e.flags) | b.flags };
            if old != Some(new) { self.top.own.insert(i.key, new); }
        }
    }
    pub fn attr(&self, mut id: u32, flags: &mut u32) -> Option<(Value, i32)> {
        for _ in 0..20 {
            let e = self.top.get(id)?;
            *flags |= e.flags;
            if e.val.ty == T_ATTR { id = e.val.data; continue; }
            if e.val.ty == T_NULL && e.val.data != EMPTY { return None; }
            return Some((e.val, e.cookie));
        }
        None
    }
    pub fn resolve(&self, cookie: i32, v: &mut Value, density: &mut u16, flags: &mut u32, last: &mut u32) -> i32 {
        let mut c = cookie;
        if v.ty == T_ATTR { match self.attr(v.data, flags) { Some((n, k)) => { *v = n; c = k; } None => return -1 } }
        self.assets().resolve(c, v, density, flags, last)
    }
}

// ---- compiled XML ----
pub struct Xml { pub d: &'static [u8], pub own: Option<Rc<Vec<u8>>>, pub pool: Pool, ids: usize, nids: u32, first: usize }
pub struct Parser { pub x: Rc<Xml>, pub off: usize, pub ev: u16, started: bool, pub src: u32 }
impl Xml {
    pub fn new(d: std::borrow::Cow<'static, [u8]>) -> Option<Xml> {
        let (d, own): (&'static [u8], _) = match d {
            std::borrow::Cow::Borrowed(b) => (b, None),
            std::borrow::Cow::Owned(v) => { let v = Rc::new(v); (unsafe { std::slice::from_raw_parts(v.as_ptr(), v.len()) }, Some(v)) }
        };
        if d.len() < 8 || rd16(d, 0) != 3 { return None; }
        let mut x = Xml { d, own, pool: Pool::new(&[]), ids: 0, nids: 0, first: d.len() };
        let mut o = rd16(d, 2) as usize;
        while o + 8 <= d.len() {
            let (t, sz) = (rd16(d, o), rd32(d, o + 4) as usize);
            match t { 1 => x.pool = Pool::new(&d[o..]), 0x180 => { x.ids = o + 8; x.nids = (sz as u32 - 8) / 4; } 0x100..=0x17f => { x.first = o; break; } _ => {} }
            if sz < 8 { break; }
            o += sz;
        }
        Some(x)
    }
}
impl Parser {
    pub fn new(x: Rc<Xml>, src: u32) -> Parser { Parser { off: x.first, x, ev: 0, started: false, src } }
    /// XmlPullParser event code.
    pub fn next(&mut self) -> i32 {
        let d = self.x.d;
        loop {
            if self.started { if self.ev == 0xffff { return 1; } let n = rd32(d, self.off + 4) as usize; if n < 8 { self.ev = 0xffff; return 1; } self.off += n; } else { self.started = true; }
            if self.off + 8 > d.len() { self.ev = 0xffff; return 1; }
            self.ev = rd16(d, self.off);
            match self.ev { 0x102 => return 2, 0x103 => return 3, 0x104 => return 4, _ => {} }
        }
    }
    pub fn line(&self) -> i32 { if self.started && self.ev != 0xffff { rd32(self.x.d, self.off + 8) as i32 } else { -1 } }
    pub fn word(&self, k: usize) -> i32 { if matches!(self.ev, 0x102..=0x104) { rd32(self.x.d, self.off + 16 + k * 4) as i32 } else { -1 } }
    pub fn count(&self) -> u32 { if self.ev == 0x102 { rd16(self.x.d, self.off + 28) as u32 } else { 0 } }
    fn at(&self, i: u32) -> Option<usize> { if i >= self.count() { return None; } Some(self.off + 16 + rd16(self.x.d, self.off + 24) as usize + rd16(self.x.d, self.off + 26) as usize * i as usize) }
    pub fn special(&self, k: usize) -> i32 { if self.ev == 0x102 { rd16(self.x.d, self.off + 30 + k * 2) as i32 - 1 } else { -1 } }
    pub fn a_ns(&self, i: u32) -> i32 { self.at(i).map_or(-1, |o| rd32(self.x.d, o) as i32) }
    pub fn a_name(&self, i: u32) -> i32 { self.at(i).map_or(-1, |o| rd32(self.x.d, o + 4) as i32) }
    pub fn a_raw(&self, i: u32) -> i32 { self.at(i).map_or(-1, |o| rd32(self.x.d, o + 8) as i32) }
    pub fn a_val(&self, i: u32) -> Value { self.at(i).map_or(Value::default(), |o| Value { ty: self.x.d[o + 15], data: rd32(self.x.d, o + 16) }) }
    pub fn a_res(&self, i: u32) -> u32 { let n = self.a_name(i); if n >= 0 && (n as u32) < self.x.nids { rd32(self.x.d, self.x.ids + n as usize * 4) } else { 0 } }
}

#[cfg(test)]
mod tests {
    use super::Config;
    fn c(l: &[u8; 2], country: &[u8; 2], script: &[u8; 4]) -> Config { Config { lang: *l, country: *country, script: *script, ..Default::default() } }
    #[test]
    fn scripts() {
        let no = b"\0\0"; let any = b"\0\0\0\0";
        for (have, want, ok) in [
            (c(b"en", no, b"Shaw"), c(b"en", b"US", any), false), (c(b"en", no, any), c(b"en", b"US", b"Shaw"), false), (c(b"en", no, any), c(b"en", b"US", b"Latn"), true),
            (c(b"sr", no, b"Latn"), c(b"sr", b"RS", any), false), (c(b"sr", no, b"Cyrl"), c(b"sr", b"RS", any), true), (c(b"zh", no, b"Hant"), c(b"zh", b"TW", any), true),
            (c(b"zh", no, b"Hans"), c(b"zh", b"TW", any), false), (c(no, no, any), c(b"zh", b"TW", any), true), (c(b"en", no, any), c(b"en", b"US", any), true),
        ] { assert_eq!(have.matches(&want), ok, "{have:?} for {want:?}"); }
    }
    #[test]
    fn regions() {
        let any = b"\0\0\0\0"; let no = b"\0\0"; let l = super::digits(*b"419"); let w = super::digits(*b"001");
        // what is asked for, and what there is: the best one first
        for (want, have) in [
            (c(b"de", b"AT", any), vec![c(b"de", b"AT", any), c(b"de", no, any), c(b"de", b"DE", any), c(b"de", b"CH", any), c(no, no, any)]),
            (c(b"es", b"AR", any), vec![c(b"es", &l, any), c(b"es", b"US", any), c(b"es", no, any), c(b"es", b"ES", any), c(no, no, any)]),
            (c(b"pt", b"AO", any), vec![c(b"pt", b"PT", any), c(b"pt", no, any), c(b"pt", b"BR", any), c(no, no, any)]),
            (c(b"en", b"IN", any), vec![c(b"en", &w, any), c(b"en", b"GB", any), c(b"en", b"US", any), c(no, no, any)]),
            (c(b"en", b"US", any), vec![c(b"en", b"US", any), c(b"en", no, any), c(no, no, any), c(b"en", b"GB", any)]),
            (c(b"zh", b"MO", any), vec![c(b"zh", b"HK", any), c(b"zh", no, b"Hant"), c(b"zh", b"TW", any), c(no, no, any)]),
        ] {
            for (i, a) in have.iter().enumerate() { assert!(a.matches(&want), "{a:?} for {want:?}"); for b in &have[i + 1..] { assert!(a.better(b, &want) && !b.better(a, &want), "{a:?} before {b:?} for {want:?}"); } }
        }
        assert!(!c(b"zh", b"CN", any).matches(&c(b"zh", b"MO", any)) && c(&super::FILIPINO[0], no, any).matches(&c(b"tl", b"PH", any)));
    }
    /// Android's own words in other languages. Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn words() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        let d: &'static [u8] = Box::leak(std::fs::read(p + "/system/framework/words.arsc").unwrap().into_boxed_slice());
        let mut a = super::Assets::default();
        a.apks = vec![std::rc::Rc::new(super::Apk::parse(Default::default(), d, "", 1))];
        let any = b"\0\0\0\0"; let no = b"\0\0";
        for (want, copy, cancel) in [
            (c(b"en", b"US", any), "Copy", "Cancel"), (c(b"in", b"ID", any), "Salin", "Batal"), (c(b"de", b"AT", any), "Kopieren", "Abbrechen"), (c(b"zh", b"MO", any), "複製", "取消"), (c(b"zh", b"CN", any), "复制", "取消"),
            (c(b"iw", b"IL", any), "העתקה", "ביטול"), (c(b"sr", no, b"Latn"), "Kopiraj", "Otkaži"), (c(b"sr", b"RS", any), "Копирај", "Откажи"), (c(b"yo", b"NG", any), "Copy", "Cancel"),
        ] {
            a.cfg = want; a.invalidate();
            for (id, w) in [(0x104_0001, copy), (0x104_0000, cancel)] { let f = a.find(id, 0).unwrap(); assert_eq!(a.apks[0].pool.raw8(super::rd32(d, f.entry + 12)).unwrap(), w.as_bytes(), "{want:?}"); }
        }
    }
}
