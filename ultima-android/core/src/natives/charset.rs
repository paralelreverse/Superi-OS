// Parts follow ICU (Unicode License), see NOTICE
//! Encodings that are older than Unicode, for mail, subtitles, songs and pages that still use them. Names and characters are in charset.bin
//! (tools/dev/charset.py): the names those of ICU, as on a phone. It is part of the program, so nobody who does not use it pays for it.
static ALL: &[u8] = include_bytes!("charset.bin");
fn names() -> (&'static str, &'static [u8]) { let n = ALL.iter().position(|b| *b == 0).unwrap(); (unsafe { std::str::from_utf8_unchecked(&ALL[..n]) }, &ALL[n + 2 & !1..]) }
/// Name, name in ICU, other names.
pub type Name = (&'static str, &'static str, Vec<&'static str>);
fn lines() -> impl Iterator<Item = std::str::Split<'static, char>> { names().0.split('\n').skip(1).map(|l| l.split('|')) }
pub fn all() -> Vec<String> { lines().filter_map(|mut l| l.next().map(String::from)).collect() }
fn line(n: &str) -> Option<[&'static str; 5]> {
    lines().map(|l| { let mut v = [""; 5]; for (a, b) in v.iter_mut().zip(l) { *a = b; } v }).find(|v| [v[0], v[1]].into_iter().chain(v[4].split(',')).any(|x| x.eq_ignore_ascii_case(n)))
}
pub fn find(n: &str) -> Option<Name> { line(n).map(|v| (v[0], v[1], v[4].split(',').collect())) }

pub struct Set {
    kind: u8, t: &'static [u8], gaps: &'static [u8],
    /// The way back, made when somebody writes: character and code
    back: Vec<(u16, u16)>,
    /// ISO-2022-JP: what the bytes mean now (0 ASCII, 1 JIS Roman, 2 JIS X 0208, 3 katakana), for reading and for writing
    read: u8, pub wrote: u8,
}
fn at(t: &[u8], i: usize) -> u16 { t.get(i * 2..i * 2 + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) }
impl Set {
    pub fn new(n: &str) -> Option<Set> {
        let v = line(n)?; let t = names().1; let kind = v[2].as_bytes()[0];
        let g = if kind == b'F' { names().0.split('\n').next().unwrap().split('|').nth(3).unwrap().parse().unwrap() } else { 0 };
        Some(Set { kind, t: &t[v[3].parse().ok()?..], gaps: &t[g..], back: vec![], read: 0, wrote: 0 })
    }
    pub fn most(&self) -> u64 { match self.kind { b'1' => 1, b'E' => 3, b'F' => 4, b'J' => 8, _ => 2 } }
    /// First and last lead byte of the square with two bytes; Shift_JIS has a hole in the middle.
    fn leads(&self) -> (u8, u8) { match self.kind { b'G' | b'F' => (0x81, 0xfe), b'B' => (0xa1, 0xf9), b'K' => (0x81, 0xfd), _ => (0x81, 0xfc) } }
    fn two(&self, a: u8, b: u8) -> u16 {
        let (l, h) = self.leads();
        if a < l || a > h || !(0x40..=0xfe).contains(&b) { return 0; }
        let mut r = (a - l) as usize;
        if h == 0xfc { if (0xa0..0xe0).contains(&a) { return 0; } if a >= 0xe0 { r -= 0x40; } }
        at(self.t, r * 191 + b as usize - 0x40)
    }
    /// A character of the Japanese standard by its row and place, both from 0x21: the table has it where Shift_JIS puts it.
    fn jis(&self, r: u8, c: u8) -> u16 {
        if !(0x21..=0x7e).contains(&r) || !(0x21..=0x7e).contains(&c) { return 0; }
        let a = (r - 0x21) / 2 + 0x81;
        self.two(if a > 0x9f { a + 0x40 } else { a }, if r & 1 == 0 { c + 0x7e } else if c >= 0x60 { c + 0x20 } else { c + 0x1f })
    }
    /// How many bytes the character has that begins like this. Never less than there are, if they are enough.
    pub fn need(&self, b: &[u8]) -> usize {
        match self.kind {
            b'1' => 1,
            b'J' => if b[0] == 0x1b { 3 } else if self.read == 2 && b[0] > 0x20 { 2 } else { 1 },
            b'E' => match b[0] { 0x8f => 3, 0x8e | 0xa1..=0xfe => 2, _ => 1 },
            b'S' => if matches!(b[0], 0x81..=0x9f | 0xe0..=0xfc) { 2 } else { 1 },
            b'F' if b.len() >= 2 && matches!(b[1], 0x30..=0x39) && b[0] > 0x80 => 4,
            _ => if (0x81..=0xfe).contains(&b[0]) { 2 } else { 1 },
        }
    }
    /// One character of as many bytes as it needs. `None`: there is no such one; 0xffff_ffff: it only changes what comes next.
    pub fn read(&mut self, b: &[u8]) -> Option<u32> {
        let some = |c: u16| if c == 0 { None } else { Some(c as u32) };
        let a = b[0];
        match (self.kind, b.len()) {
            (b'J', 3) => { self.read = match &b[1..] { b"(B" => 0, b"(J" => 1, b"$@" | b"$B" => 2, b"(I" => 3, _ => return None }; Some(!0) }
            (b'J', 2) => some(self.jis(b[0], b[1])),
            (b'J', _) if self.read == 3 && (0x21..=0x5f).contains(&a) => Some(0xff40 + a as u32),
            (_, 1) if a < 0x80 => Some(a as u32),
            (b'1', _) => some(at(self.t, a as usize - 128)),
            (b'S', 1) => if (0xa1..=0xdf).contains(&a) { Some(0xfec0 + a as u32) } else { None },
            (b'G' | b'F', 1) => if a == 0x80 { Some(0x20ac) } else { None },
            (b'E', 2) if a == 0x8e => if (0xa1..=0xdf).contains(&b[1]) { Some(0xfec0 + b[1] as u32) } else { None },
            (b'E', 2) => if b[1] > 0xa0 { some(self.jis(a - 0x80, b[1] - 0x80)) } else { None },
            (b'F', 4) => {
                if !(0x81..=0xfe).contains(&b[2]) || !(0x30..=0x39).contains(&b[3]) { return None; }
                let n = (((a - 0x81) as u32 * 10 + (b[1] - 0x30) as u32) * 126 + (b[2] - 0x81) as u32) * 10 + (b[3] - 0x30) as u32;
                if n >= 189_000 { let c = n - 189_000 + 0x10000; return if c < 0x11_0000 { Some(c) } else { None }; }
                if n >= 39_420 { return None; }
                let k = (0..at(self.gaps, 0) as usize).take_while(|k| at(self.gaps, 1 + k * 2) as u32 <= n).last()?;
                Some(at(self.gaps, 2 + k * 2) as u32 + n - at(self.gaps, 1 + k * 2) as u32)
            }
            (_, 2) => some(self.two(a, b[1])),
            _ => None,
        }
    }
    fn code(&mut self, c: u32) -> Option<u16> {
        if c >= 0x10000 || c == 0 { return None; }
        if self.back.is_empty() {
            if self.kind == b'1' { return (0..128).find(|i| at(self.t, *i) as u32 == c).map(|i| i as u16 + 128); }
            let (l, h) = self.leads();
            for a in l..=h {
                // the second home of the characters that IBM added; nobody writes them there
                if h == 0xfc && matches!(a, 0xed | 0xee) { continue; }
                for b in 0x40..=0xfeu8 { let u = self.two(a, b); if u != 0 { self.back.push((u, (a as u16) << 8 | b as u16)); } }
            }
            self.back.sort_unstable(); self.back.dedup_by_key(|x| x.0); self.back.shrink_to_fit();
        }
        self.back.binary_search_by_key(&(c as u16), |x| x.0).ok().map(|i| self.back[i].1)
    }
    /// The bytes of a character, and what the ones after it mean then (`wrote`).
    pub fn write(&mut self, c: u32, o: &mut [u8; 8]) -> Option<(usize, u8)> {
        if self.kind == b'J' {
            let (to, b) = if c < 0x80 { (0, [c as u8, 0]) } else { (2, self.kuten(c)?) };
            let mut n = 0;
            if to != self.wrote { o[..3].copy_from_slice(if to == 0 { b"\x1b(B" } else { b"\x1b$B" }); n = 3; }
            o[n] = b[0]; n += 1; if to == 2 { o[n] = b[1]; n += 1; }
            return Some((n, to));
        }
        let half = (0xff61..=0xff9f).contains(&c);
        let n = match self.kind {
            _ if c < 0x80 => { o[0] = c as u8; 1 }
            b'1' => { o[0] = self.code(c)? as u8; 1 }
            b'S' if half => { o[0] = (c - 0xfec0) as u8; 1 }
            b'E' if half => { o[0] = 0x8e; o[1] = (c - 0xfec0) as u8; 2 }
            b'E' => { let k = self.kuten(c)?; o[0] = k[0] + 0x80; o[1] = k[1] + 0x80; 2 }
            b'G' if c == 0x20ac => { o[0] = 0x80; 1 }
            k => match self.code(same(k, c)) {
                Some(v) => { o[..2].copy_from_slice(&v.to_be_bytes()); 2 }
                None if k == b'F' => {
                    let mut n = if c >= 0x10000 { c - 0x10000 + 189_000 } else {
                        let k = (0..at(self.gaps, 0) as usize).take_while(|k| at(self.gaps, 2 + k * 2) as u32 <= c).last()?;
                        c - at(self.gaps, 2 + k * 2) as u32 + at(self.gaps, 1 + k * 2) as u32
                    };
                    for (i, (m, a)) in [(10, 0x30), (126, 0x81), (10, 0x30), (126, 0x81)].into_iter().enumerate() { o[3 - i] = (n % m) as u8 + a; n /= m; }
                    4
                }
                None => return None,
            }
        };
        Some((n, 0))
    }
    fn kuten(&mut self, c: u32) -> Option<[u8; 2]> {
        let v = self.code(same(b'S', c))?; let (a, b) = ((v >> 8) as u8, v as u8);
        let r = (if a >= 0xe0 { a - 0x40 } else { a } - 0x81) as u32 * 2 + 0x21 + (b >= 0x9f) as u32;
        if r > 0x7e { return None; }
        Some([r as u8, if b >= 0x9f { b - 0x7e } else if b >= 0x80 { b - 0x20 } else { b - 0x1f }])
    }
    pub fn again(&mut self) { self.read = 0; }
}
/// Windows writes a few signs of Japanese with other characters than the standard.
fn same(k: u8, c: u32) -> u32 { if k != b'S' { return c; } match c { 0xff5e => 0x301c, 0x2225 => 0x2016, 0xff0d => 0x2212, 0xffe0 => 0xa2, 0xffe1 => 0xa3, 0xffe2 => 0xac, _ => c } }
