//! Zip archives read in place from a mapped file. The index is one u32 per
//! entry, so a 27,000-entry APK costs about 200 KiB instead of megabytes.
use crate::dex::{hash_bytes, rd16, rd32};
use crate::vm::Vm;

#[cfg_attr(test, derive(Default))]
pub struct Zip { pub data: &'static [u8], pub cd: usize, pub count: u32, tab: Vec<u32>, order: Vec<u32>, pub path: String }
#[derive(Clone, Copy)]
pub struct Entry { pub name: &'static [u8], pub method: u16, pub flags: u16, pub crc: u32, pub csize: u32, pub size: u32, pub lho: u32, pub time: u32 }
impl Entry {
    pub fn at(p: *const u8) -> Entry {
        unsafe {
            crate::mem::need(p, 46);
            let d = std::slice::from_raw_parts(p, 46);
            crate::mem::need(p, 46 + rd16(d, 28) as usize);
            Entry {
                name: std::slice::from_raw_parts(p.add(46), rd16(d, 28) as usize), flags: rd16(d, 8), method: rd16(d, 10), time: rd32(d, 12),
                crc: rd32(d, 16), csize: rd32(d, 20), size: rd32(d, 24), lho: rd32(d, 42),
            }
        }
    }
    /// 0 its name, 1 what programs have to say about it, 2 what people have
    pub fn part(p: *const u8, which: i32) -> &'static [u8] {
        unsafe {
            crate::mem::need(p, 46);
            let n = [28, 30, 32].map(|o| rd16(std::slice::from_raw_parts(p, 46), o) as usize);
            let (o, n) = match which { 0 => (46, n[0]), 1 => (46 + n[0], n[1]), 2 => (46 + n[0] + n[1], n[2]), _ => (46, 0) };
            crate::mem::need(p, o + n);
            std::slice::from_raw_parts(p.add(o), n)
        }
    }
}
impl Zip {
    pub fn open(vm: &mut Vm, path: &str) -> Option<Zip> { let d = vm.ext.files.map_file(path)?; Zip::parse(d, path) }
    /// Where the list of entries ends
    fn end(d: &[u8]) -> Option<usize> { (d.len().saturating_sub(66000)..=d.len().checked_sub(22)?).rev().find(|e| rd32(d, *e) == 0x0605_4b50) }
    /// What people have to say about all of it
    pub fn comment(&self) -> &'static [u8] { Zip::end(self.data).and_then(|e| self.data.get(e + 22..e + 22 + rd16(self.data, e + 20) as usize)).unwrap_or(&[]) }
    pub fn parse(data: &'static [u8], path: &str) -> Option<Zip> {
        let e = Zip::end(data)?;
        let count = rd16(data, e + 10) as u32;
        let cd = rd32(data, e + 16) as usize;
        if cd > data.len() { return None; }
        let cap = (count as usize * 4 / 3 + 1).next_power_of_two();
        let mut tab = vec![0u32; cap];
        let mut order = Vec::with_capacity(count as usize);
        let mut o = cd;
        for _ in 0..count {
            if o + 46 > data.len() || rd32(data, o) != 0x0201_4b50 { return None; }
            let n = rd16(data, o + 28) as usize;
            if o + 46 + n > data.len() { return None; }
            crate::mem::at(data, o + 46, n);
            let mut h = hash_bytes(&data[o + 46..o + 46 + n]) as usize & (cap - 1);
            while tab[h] != 0 { h = (h + 1) & (cap - 1); }
            tab[h] = o as u32;
            order.push(o as u32);
            o += 46 + n + rd16(data, o + 30) as usize + rd16(data, o + 32) as usize;
            if o > data.len() { return None; }
        }
        Some(Zip { data, cd, count, tab, order, path: path.to_string() })
    }
    /// One without anything in it
    pub fn none(path: &str) -> Zip { Zip { data: &[], cd: 0, count: 0, tab: vec![0], order: vec![], path: path.to_string() } }
    pub fn find(&self, name: &[u8]) -> Option<*const u8> {
        let m = self.tab.len() - 1;
        let mut h = hash_bytes(name) as usize & m;
        while self.tab[h] != 0 {
            let o = self.tab[h] as usize;
            let n = rd16(self.data, o + 28) as usize;
            crate::mem::at(self.data, o + 46, n);
            if &self.data[o + 46..o + 46 + n] == name { return Some(unsafe { self.data.as_ptr().add(o) }); }
            h = (h + 1) & m;
        }
        None
    }
    pub fn nth(&self, i: u32) -> *const u8 { unsafe { self.data.as_ptr().add(self.order[i as usize] as usize) } }
    pub fn entry(&self, name: &str) -> Option<Entry> { self.find(name.as_bytes()).map(Entry::at) }
    /// Stored bytes of an entry, still compressed if it is.
    /// Nothing if the archive is damaged and does not have them.
    pub fn raw(&self, e: &Entry) -> &'static [u8] { let o = self.offset(e); self.data.get(o..o + e.csize as usize).unwrap_or(&[]) }
    pub fn offset(&self, e: &Entry) -> usize { let l = e.lho as usize; if l + 30 > self.data.len() { return self.data.len(); } l + 30 + rd16(self.data, l + 26) as usize + rd16(self.data, l + 28) as usize }
    /// Uncompressed content; borrowed from the mapping when stored.
    pub fn read(&self, name: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
        let e = self.entry(name)?;
        let r = self.raw(&e);
        if e.method == 0 { crate::mem::all(r); return Some(r.into()); }
        crate::inflate::whole(r, e.size as usize).map(|v| v.into())
    }
}
