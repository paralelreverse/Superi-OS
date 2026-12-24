//! Reads the files in which Windows keeps its registry ("hives"). Only reads, and trusts nothing in
//! them: every place is checked, so a damaged file gives fewer answers and never a crash.

use std::path::Path;
use std::{fs, io};

const FIRST_CELL: usize = 4096;
const ASCII_KEY: u16 = 0x20;
const ASCII_VALUE: u16 = 1;
/// Longer data is cut into pieces of this size.
const PIECE: usize = 16344;
/// Lists of keys can point to lists. A damaged file could do so for ever.
const DEEPEST: usize = 4;

pub struct Hive {
    data: Vec<u8>,
    root: usize,
    /// Windows was not shut down fully: the newest changes are not in the file.
    pub unfinished: bool,
}

#[derive(Clone, Copy)]
pub struct Key<'a> {
    hive: &'a Hive,
    at: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub name: String,
    pub kind: u32,
    pub data: Vec<u8>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Names are stored with one byte per letter when that is enough.
fn name(bytes: &[u8], ascii: bool) -> String {
    if ascii { bytes.iter().map(|&b| b as char).collect() } else { utf16(bytes) }
}

impl Hive {
    pub fn open(file: &Path) -> io::Result<Self> {
        Self::from_bytes(fs::read(file)?).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a registry file"))
    }

    pub fn from_bytes(data: Vec<u8>) -> Option<Self> {
        if data.get(..4)? != b"regf" {
            return None;
        }
        let unfinished = u32_at(&data, 4)? != u32_at(&data, 8)?;
        let root = u32_at(&data, 36)? as usize;
        let hive = Self { data, root, unfinished };
        hive.key_at(hive.root)?;
        Some(hive)
    }

    /// The content of one cell. Its size is negative while it is in use.
    fn cell(&self, offset: usize) -> Option<&[u8]> {
        let at = FIRST_CELL.checked_add(offset)?;
        let size = (u32_at(&self.data, at)? as i32).checked_neg().filter(|s| *s > 4)? as usize;
        self.data.get(at + 4..at.checked_add(size)?)
    }

    fn key_at(&self, offset: usize) -> Option<Key<'_>> {
        let cell = self.cell(offset)?;
        (cell.get(..2)? == b"nk" && cell.len() >= 76).then_some(Key { hive: self, at: offset })
    }

    pub fn root(&self) -> Key<'_> {
        Key { hive: self, at: self.root }
    }

    /// The key at that path, names in any mix of capitals.
    pub fn key(&self, path: &str) -> Option<Key<'_>> {
        self.root().key(path)
    }

    fn collect<'a>(&'a self, offset: usize, deep: usize, found: &mut Vec<Key<'a>>) -> Option<()> {
        let list = self.cell(offset)?;
        let count = u16_at(list, 2)? as usize;
        let step = match list.get(..2)? {
            b"lf" | b"lh" => 8,
            b"li" | b"ri" => 4,
            _ => return None,
        };
        for n in 0..count {
            let Some(next) = u32_at(list, 4 + n * step) else { break };
            if &list[..2] == b"ri" {
                if deep < DEEPEST {
                    self.collect(next as usize, deep + 1, found);
                }
            } else if let Some(key) = self.key_at(next as usize) {
                found.push(key);
            }
        }
        Some(())
    }

    fn value_at(&self, offset: usize) -> Option<Value> {
        let cell = self.cell(offset)?;
        if cell.get(..2)? != b"vk" {
            return None;
        }
        let name_len = u16_at(cell, 2)? as usize;
        let size = u32_at(cell, 4)?;
        let ascii = u16_at(cell, 16)? & ASCII_VALUE != 0;
        let name = name(cell.get(20..20 + name_len)?, ascii);
        // Up to four bytes stand where the place of the data would be.
        let data = if size & 0x8000_0000 != 0 {
            cell.get(8..8 + ((size & 0x7fff_ffff) as usize).min(4))?.to_vec()
        } else {
            self.long_data(u32_at(cell, 8)? as usize, size as usize)?
        };
        Some(Value { name, kind: u32_at(cell, 12)?, data })
    }

    fn long_data(&self, offset: usize, size: usize) -> Option<Vec<u8>> {
        if size == 0 {
            return Some(Vec::new());
        }
        let cell = self.cell(offset)?;
        if size <= PIECE || cell.get(..2)? != b"db" {
            return Some(cell.get(..size)?.to_vec());
        }
        let list = self.cell(u32_at(cell, 4)? as usize)?;
        let mut all = Vec::new();
        for n in 0..u16_at(cell, 2)? as usize {
            let piece = self.cell(u32_at(list, n * 4)? as usize)?;
            let left = size.checked_sub(all.len())?;
            all.extend_from_slice(piece.get(..left.min(PIECE))?);
        }
        (all.len() == size).then_some(all)
    }
}

impl<'a> Key<'a> {
    fn cell(&self) -> &'a [u8] {
        self.hive.cell(self.at).unwrap_or_default()
    }

    pub fn name(&self) -> String {
        let cell = self.cell();
        let ascii = u16_at(cell, 2).is_some_and(|f| f & ASCII_KEY != 0);
        let len = u16_at(cell, 72).unwrap_or(0) as usize;
        name(cell.get(76..76 + len).unwrap_or_default(), ascii)
    }

    pub fn keys(&self) -> Vec<Key<'a>> {
        let cell = self.cell();
        let mut found = Vec::new();
        if u32_at(cell, 20).is_some_and(|n| n > 0) {
            if let Some(list) = u32_at(cell, 28) {
                self.hive.collect(list as usize, 0, &mut found);
            }
        }
        found
    }

    pub fn values(&self) -> Vec<Value> {
        let cell = self.cell();
        let count = u32_at(cell, 36).unwrap_or(0) as usize;
        let Some(list) = u32_at(cell, 40).filter(|_| count > 0).and_then(|at| self.hive.cell(at as usize)) else {
            return Vec::new();
        };
        (0..count).map_while(|n| u32_at(list, n * 4)).filter_map(|at| self.hive.value_at(at as usize)).collect()
    }

    pub fn key(&self, path: &str) -> Option<Key<'a>> {
        let mut here = *self;
        for part in path.split('\\').filter(|p| !p.is_empty()) {
            here = here.keys().into_iter().find(|k| k.name().to_lowercase() == part.to_lowercase())?;
        }
        Some(here)
    }

    /// The value with that name; an empty name is the one Windows shows as "(Default)".
    pub fn value(&self, name: &str) -> Option<Value> {
        self.values().into_iter().find(|v| v.name.to_lowercase() == name.to_lowercase())
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.value(name)?.text().filter(|t| !t.trim().is_empty())
    }

    pub fn number(&self, name: &str) -> Option<u32> {
        self.value(name)?.number()
    }
}

pub const TEXT: u32 = 1;
pub const TEXT_WITH_VARIABLES: u32 = 2;
pub const NUMBER: u32 = 4;

impl Value {
    pub fn text(&self) -> Option<String> {
        if self.kind != TEXT && self.kind != TEXT_WITH_VARIABLES {
            return None;
        }
        let all = utf16(&self.data);
        Some(all.split('\0').next().unwrap_or_default().to_string())
    }

    pub fn number(&self) -> Option<u32> {
        (self.kind == NUMBER).then(|| u32_at(&self.data, 0)).flatten()
    }
}

/// Makes small registry files for the tests.
#[cfg(test)]
pub mod made {
    use super::*;

    #[derive(Default, Clone)]
    pub struct Made {
        pub name: String,
        pub keys: Vec<Made>,
        pub values: Vec<(String, u32, Vec<u8>)>,
    }

    impl Made {
        pub fn set(&mut self, path: &str, name: &str, kind: u32, data: Vec<u8>) {
            let mut here = self;
            for part in path.split('\\').filter(|p| !p.is_empty()) {
                let at = here.keys.iter().position(|k| k.name == part).unwrap_or_else(|| {
                    here.keys.push(Made { name: part.into(), ..Made::default() });
                    here.keys.len() - 1
                });
                here = &mut here.keys[at];
            }
            here.values.push((name.into(), kind, data));
        }

        pub fn text(&mut self, path: &str, name: &str, text: &str) {
            self.set(path, name, TEXT, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect());
        }

        pub fn number(&mut self, path: &str, name: &str, n: u32) {
            self.set(path, name, NUMBER, n.to_le_bytes().to_vec());
        }

        pub fn bytes(&self) -> Vec<u8> {
            let mut cells = Vec::new();
            let root = self.write(&mut cells);
            let mut all = vec![0u8; FIRST_CELL];
            all[..4].copy_from_slice(b"regf");
            all[36..40].copy_from_slice(&root.to_le_bytes());
            all.extend(cells);
            all
        }

        fn write(&self, out: &mut Vec<u8>) -> u32 {
            let keys: Vec<u32> = self.keys.iter().map(|k| k.write(out)).collect();
            let values: Vec<u32> = self
                .values
                .iter()
                .map(|(name, kind, data)| {
                    let mut v = b"vk".to_vec();
                    v.extend((name.len() as u16).to_le_bytes());
                    if data.len() <= 4 {
                        v.extend((data.len() as u32 | 0x8000_0000).to_le_bytes());
                        let mut short = data.clone();
                        short.resize(4, 0);
                        v.extend(short);
                    } else {
                        let at = if data.len() > PIECE {
                            let pieces: Vec<u8> = data.chunks(PIECE).flat_map(|p| add(out, p).to_le_bytes()).collect();
                            let list = add(out, &pieces);
                            let mut db = b"db".to_vec();
                            db.extend((data.len().div_ceil(PIECE) as u16).to_le_bytes());
                            db.extend(list.to_le_bytes());
                            add(out, &db)
                        } else {
                            add(out, data)
                        };
                        v.extend((data.len() as u32).to_le_bytes());
                        v.extend(at.to_le_bytes());
                    }
                    v.extend(kind.to_le_bytes());
                    v.extend([1, 0, 0, 0]);
                    v.extend(name.bytes());
                    add(out, &v)
                })
                .collect();
            let mut key = vec![0u8; 76];
            key[..2].copy_from_slice(b"nk");
            key[2] = ASCII_KEY as u8;
            key[72..74].copy_from_slice(&(self.name.len() as u16).to_le_bytes());
            key.extend(self.name.bytes());
            if !keys.is_empty() {
                let mut list = b"lh".to_vec();
                list.extend((keys.len() as u16).to_le_bytes());
                keys.iter().for_each(|k| list.extend(k.to_le_bytes().into_iter().chain([0; 4])));
                // Large keys have a list of lists.
                let list = add(out, &list);
                let mut lists = b"ri\x01\0".to_vec();
                lists.extend(list.to_le_bytes());
                let lists = add(out, &lists);
                key[20..24].copy_from_slice(&(keys.len() as u32).to_le_bytes());
                key[28..32].copy_from_slice(&lists.to_le_bytes());
            }
            if !values.is_empty() {
                let list: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
                let list = add(out, &list);
                key[36..40].copy_from_slice(&(values.len() as u32).to_le_bytes());
                key[40..44].copy_from_slice(&list.to_le_bytes());
            }
            add(out, &key)
        }
    }

    fn add(out: &mut Vec<u8>, content: &[u8]) -> u32 {
        let at = out.len() as u32;
        let size = (content.len() + 4).next_multiple_of(8).max(8);
        out.extend((-(size as i32)).to_le_bytes());
        out.extend(content);
        out.resize(at as usize + size, 0);
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys_text_numbers_and_long_data() {
        let mut m = made::Made::default();
        m.text(r"Microsoft\Windows", "Name", "Äpfel & Birnen");
        m.number(r"Microsoft\Windows", "Count", 7);
        m.set(r"Microsoft\Windows", "Long", 3, vec![5; PIECE * 2 + 10]);
        m.text(r"Other", "", "the default");
        let hive = Hive::from_bytes(m.bytes()).unwrap();
        let key = hive.key(r"MICROSOFT\windows").unwrap();
        assert_eq!(key.text("name").as_deref(), Some("Äpfel & Birnen"));
        assert_eq!(key.number("Count"), Some(7));
        assert_eq!(key.value("Long").unwrap().data, vec![5; PIECE * 2 + 10]);
        assert_eq!(hive.key("Other").unwrap().text("").as_deref(), Some("the default"));
        assert!(hive.key(r"Microsoft\Nothing").is_none());
        assert!(!hive.unfinished);
    }

    #[test]
    fn a_damaged_file_never_crashes_it() {
        let mut m = made::Made::default();
        (0..40).for_each(|n| m.text(&format!("Key{n}"), "Name", "text that is long enough"));
        let good = m.bytes();
        fn visit(key: Key<'_>, deep: usize) {
            key.name();
            key.values();
            if deep < 6 {
                key.keys().into_iter().for_each(|k| visit(k, deep + 1));
            }
        }
        for at in (0..good.len()).step_by(3).filter(|at| *at < 48 || *at >= FIRST_CELL) {
            let mut bad = good.clone();
            bad[at] ^= 0xff;
            if let Some(hive) = Hive::from_bytes(bad) {
                visit(hive.root(), 0);
            }
        }
        for len in (0..good.len()).step_by(101) {
            if let Some(hive) = Hive::from_bytes(good[..len].to_vec()) {
                visit(hive.root(), 0);
            }
        }
    }
}
