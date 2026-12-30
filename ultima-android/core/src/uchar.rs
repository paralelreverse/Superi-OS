// Parts follow ICU (Unicode License), see NOTICE
//! What is known of every character: its kind, its number, which way it runs, its other case. The tables are ICU's; they
//! lie in its data file, which the image has anyway, and are read in place.
use std::sync::OnceLock;

pub(crate) fn w16(d: &[u8], o: usize) -> usize { crate::mem::at(d, o, 2); u16::from_le_bytes([d[o], d[o + 1]]) as usize }
pub(crate) fn w32(d: &[u8], o: usize) -> usize { crate::mem::at(d, o, 4); u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as usize }
/// A table with a number for every character
#[derive(Clone, Copy)]
pub(crate) struct Table { d: &'static [u8], at: usize, high: u32, last: usize }
impl Table {
    pub fn new(d: &'static [u8], t: usize) -> Table { Table { d, at: t + 16, high: (w16(d, t + 14) as u32) << 11, last: w16(d, t + 6) + (w16(d, t + 8) << 2) - 4 } }
    pub fn get(&self, c: u32) -> usize {
        let ix = |i: usize| w16(self.d, self.at + i * 2);
        let low = (c & 31) as usize;
        ix(match c {
            0xd800..=0xdbff => (ix((c >> 5) as usize + 0x140) << 2) + low,
            0..=0xffff => (ix((c >> 5) as usize) << 2) + low,
            _ if c >= self.high => self.last,
            _ => (ix(ix(0x820 + (c >> 11) as usize) + (c >> 5 & 63) as usize) << 2) + low,
        })
    }
}
/// `kinds`: kind and number. `more`: where the bits of a character are among `words`. `odd`: characters whose cases are not one step apart
struct Icu { kinds: Table, more: Table, words: (&'static [u8], usize), /* scripts of characters that several use */ exts: usize, ways: Table, /* characters that turn into another one from right to left, and how many */ turned: (&'static [u8], usize, usize), cases: Table, odd: (&'static [u8], usize) }
static ICU: OnceLock<Icu> = OnceLock::new();
/// `dat`: ICU's data file
pub fn open(dat: &'static [u8]) -> Option<()> {
    let _ = DATA.set(dat);
    let of = |n: &str| { let d = crate::natives::bundle::item(dat, n)?; Some((d, w16(d, 0))) };
    let ((p, h), (b, i), (c, j)) = (of("uprops.icu")?, of("ubidi.icu")?, of("ucase.icu")?);
    let at = |k: usize| h + w32(p, h + k * 4) * 4;
    let (ways, cases) = (i + w32(b, i) * 4, j + w32(c, j) * 4);
    let _ = ICU.set(Icu { kinds: Table::new(p, h + 64), more: Table::new(p, at(3)), words: (p, at(4)), exts: at(6), ways: Table::new(b, ways), turned: (b, ways + w32(b, i + 8), w32(b, i + 12)), cases: Table::new(c, cases), odd: (c, cases + w32(c, j + 8)) });
    Some(())
}

/// Kinds in Java's numbers: 1 capital, 2 small letter, 3 title, 4 modifier, 5 other letter, 6..8 marks, 9 digit, 10 letter as number, 11 other number, 12..14 space, line, paragraph,
/// 15 control, 16 format, 18 private, 19 half a character, 20..24 dash, start, end, connector, other punctuation, 25..28 math, money, modifier, other symbol, 29 and 30 quotes
pub fn kind(c: u32) -> u8 {
    const ASCII: &[u8; 128] = b"OOOOOOOOOOOOOOOOOOOOOOOOOOOOOOOO\x0c\x18\x18\x18\x1a\x18\x18\x18\x15\x16\x18\x19\x18\x14\x18\x18\t\t\t\t\t\t\t\t\t\t\x18\x18\x19\x19\x19\x18\x18\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x15\x18\x16\x1b\x17\x1b\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x15\x19\x16\x19O";
    if c < 128 { let k = ASCII[c as usize]; return if k == b'O' { 15 } else { k }; }
    match ICU.get() { Some(i) => { let k = i.kinds.get(c) as u8 & 31; if k > 16 { k + 1 } else { k } } None => guess(c) }
}
/// Without ICU's data
fn guess(c: u32) -> u8 {
    let Some(x) = char::from_u32(c) else { return if c < 0xe000 { 19 } else { 0 } };
    if x.is_control() { 15 } else if x.is_whitespace() { 12 } else if x.is_uppercase() { 1 } else if x.is_lowercase() { 2 } else if x.is_numeric() { 11 } else if x.is_alphabetic() { 5 } else { 0 }
}
/// Bits that say yes or no
pub const SPACE: u32 = 0;
pub const ALPHABETIC: u32 = 8;
pub const IDEOGRAPHIC: u32 = 9;
pub const IGNORABLE: u32 = 19;
pub const EXTEND: u32 = 13;
pub const ID_START: u32 = 24;
pub const ID_PART: u32 = 25;
fn word(c: u32, k: usize) -> usize { ICU.get().map_or(0, |i| w32(i.words.0, i.words.1 + (i.more.get(c) + k) * 4)) }
pub fn is(c: u32, bit: u32) -> bool { if ICU.get().is_none() { let k = kind(c); return match bit { SPACE => matches!(k, 12..=14), ALPHABETIC | ID_START => matches!(k, 1..=5 | 10), ID_PART => matches!(k, 1..=10), _ => false }; } word(c, 1) >> bit & 1 != 0 }
/// How wide it is in East Asia, in ICU's numbers: 0 it does not matter, 1 it depends, 2 half, 3 full, 4 narrow, 5 wide
pub fn wide(c: u32) -> usize { word(c, 0) >> 17 & 7 }

/// The number that a character stands for
pub fn number(c: u32) -> Option<f64> {
    let Some(i) = ICU.get() else { return char::from_u32(c)?.to_digit(10).map(|d| d as f64) };
    let n = (i.kinds.get(c) >> 6) as i32;
    let small = |k: i32, d: i32| (2 * (k & 3) + 1) as f64 / (d << (k >> 2)) as f64;
    Some(match n {
        0 => return None,
        1..=10 => (n - 1) as f64,
        11..=20 => (n - 11) as f64,
        21..=0xaf => (n - 21) as f64,
        0xb0..=0x1df => ((n >> 4) - 12) as f64 / ((n & 15) + 1) as f64,
        0x1e0..=0x2ff => ((n >> 5) - 14) as f64 * 10f64.powi((n & 31) + 2),
        0x300..=0x323 => ((n >> 2) - 0xbf) as f64 * 60f64.powi((n & 3) + 1),
        0x324..=0x33b => small(n - 0x324, 20),
        0x33c..=0x34b => small(n - 0x33c, 32),
        _ => return None,
    })
}
/// A letter as a digit above nine, as Latin and its wide twins have it
fn letter(c: u32) -> Option<u32> { Some(match c { 0x41..=0x5a => c - 0x37, 0x61..=0x7a => c - 0x57, 0xff21..=0xff3a => c - 0xff17, 0xff41..=0xff5a => c - 0xff37, _ => return None }) }
pub fn digit(c: u32, radix: u32) -> i32 {
    let v = match ICU.get() { Some(i) if c >= 128 => match i.kinds.get(c) >> 6 { n @ 1..=10 => Some(n as u32 - 1), _ => None }, _ => (48..58).contains(&c).then(|| c - 48) }.or_else(|| letter(c));
    v.filter(|v| *v < radix).map_or(-1, |v| v as i32)
}
/// What Character.getNumericValue says: -1 nothing, -2 not a whole number
pub fn numeric(c: u32) -> i32 {
    if let Some(v) = letter(c) { return v as i32; }
    match number(c) { None => -1, Some(v) if v < 0. || v.fract() != 0. => -2, Some(v) => v as i32 }
}

/// Which way it runs, in Java's numbers: 0 left to right, 1 right to left, 2 Arabic letter, 3 digit, 4 plus and minus, 5 beside numbers, 6 Arabic digit, 7 between digits, 8 mark, 9 nothing to see,
/// 10 paragraph, 11 tab, 12 space, 13 anything else, 14..22 orders for the direction; 255 there is no such character
pub fn way(c: u32) -> u8 {
    let Some(i) = ICU.get() else { return match c { 48..=57 => 3, 32 => 12, 0x590..=0x5ff => 1, 0x600..=0x7bf => 2, _ if kind(c) < 6 => 0, _ => 13 } };
    if kind(c) == 0 { return 255; }
    WAYS[(i.ways.get(c) & 31).min(22)]
}
const WAYS: [u8; 23] = [0, 1, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 15, 2, 16, 17, 18, 8, 9, 21, 19, 20, 22];
/// The same for characters that do not exist yet, too: they run as those around them will
pub fn run(c: u32) -> u8 { match ICU.get() { Some(i) => WAYS[(i.ways.get(c) & 31).min(22)], None => way(c) } }
/// 1 for a bracket that opens, 2 for one that closes
pub fn bracket(c: u32) -> u8 { ICU.get().map_or(0, |i| (i.ways.get(c) >> 8 & 3) as u8) }
/// The same in ICU's own numbers, that is what the class Character of Android asks for and translates itself
pub fn way_icu(c: u32) -> u8 { ICU.get().map_or(0, |i| i.ways.get(c) as u8 & 31) }
pub fn mirrored(c: u32) -> bool { match ICU.get() { Some(i) => i.ways.get(c) >> 12 & 1 != 0, None => c < 128 && b"()<>[]{}".contains(&(c as u8)) } }
/// The other bracket of a pair, for text from right to left
pub fn mirror(c: u32) -> u32 {
    let Some(i) = ICU.get() else { return match c { 40 => 41, 41 => 40, 60 => 62, 62 => 60, 91 => 93, 93 => 91, 123 => 125, 125 => 123, _ => c } };
    let step = i.ways.get(c) as u16 as i16 >> 13;
    if step != -4 { return (c as i32 + step as i32) as u32; }
    let (d, at, n) = i.turned;
    (0..n).map(|k| w32(d, at + k * 4)).find(|m| m & 0x1f_ffff == c as usize).map_or(c, |m| w32(d, at + (m >> 21) * 4) as u32 & 0x1f_ffff)
}
/// How a letter joins those beside it: 0 not at all, 1 only with the one before it, 2 with both, 3 it is not there for this
pub fn joins(c: u32) -> u8 { ICU.get().map_or(0, |i| [0, 2, 2, 0, 1, 3, 0, 0][i.ways.get(c) >> 5 & 7]) }

/// 0 none, 1 small, 2 capital, 3 title
pub fn case(c: u32) -> u8 { match ICU.get() { Some(i) => i.cases.get(c) as u8 & 3, None => match kind(c) { 2 => 1, 1 => 2, k => (k == 3) as u8 * 3 } } }
/// Marks and the like, which are looked past when the letters beside something count
pub fn ignorable(c: u32) -> bool { ICU.get().map_or(false, |i| i.cases.get(c) & 4 != 0) }
/// `to`: 0 small, 2 capital, 3 title
fn turn(c: u32, to: usize) -> u32 {
    let Some(i) = ICU.get() else { return char::from_u32(c).map_or(c, |x| if to == 0 { one(x.to_lowercase(), c) } else { one(x.to_uppercase(), c) }) };
    let v = i.cases.get(c);
    let fits = if to == 0 { v & 2 != 0 } else { v & 3 == 1 };
    if v & 8 == 0 { return if fits { (c as i32 + (v as u16 as i16 >> 7) as i32) as u32 } else { c }; }
    let e = i.odd.1 + (v >> 4) * 2;
    let w = w16(i.odd.0, e);
    let slot = |k: usize| if w >> k & 1 == 0 { None } else { let n = (w & (1 << k) - 1).count_ones() as usize; Some(if w & 0x100 == 0 { w16(i.odd.0, e + 2 + n * 2) } else { w16(i.odd.0, e + 2 + n * 4) << 16 | w16(i.odd.0, e + 4 + n * 4) } as u32) };
    if let Some(d) = slot(4).filter(|_| fits) { return if w & 0x400 == 0 { c + d } else { c - d }; }
    slot(to).or_else(|| if to == 3 { slot(2) } else { None }).unwrap_or(c)
}
fn one(mut i: impl ExactSizeIterator<Item = char>, c: u32) -> u32 { if i.len() == 1 { i.next().unwrap() as u32 } else { c } }
pub fn lower(c: u32) -> u32 { if c < 128 { (c as u8).to_ascii_lowercase() as u32 } else { turn(c, 0) } }
pub fn upper(c: u32) -> u32 { if c < 128 { (c as u8).to_ascii_uppercase() as u32 } else { turn(c, 2) } }
pub fn title(c: u32) -> u32 { if c < 128 { (c as u8).to_ascii_uppercase() as u32 } else { turn(c, 3) } }

/// A piece of ICU's data file
pub fn part(name: &str) -> Option<&'static [u8]> { crate::natives::bundle::item(DATA.get()?, name) }
// properties in ICU's numbers (UProperty)
const BLOCK: u32 = 0x1001;
const ORDER: u32 = 0x1002;
const SCRIPT: u32 = 0x100a;
const KINDS: u32 = 0x2000;
/// Where the answers to those that say yes or no lie: which bit of the second word, from 32 on of the third; 99: somewhere else
const BITS: [u8; 65] = [8, 7, 99, 99, 1, 19, 20, 10, 11, 99, 26, 13, 14, 6, 2, 25, 24, 9, 15, 16, 99, 21, 99, 5, 12, 3, 17, 99, 4, 18, 99, 0, 23, 22, 99, 27, 28, 99, 99, 99, 99, 99, 29, 30,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 60, 61, 62, 63, 59, 99, 31, 58];
/// The number of a property, or of a value that the property `of` can have, by any of its names (pnames.icu). Case, spaces and lines do not count
fn named(name: &str, of: Option<u32>) -> Option<u32> {
    let d = part("pnames.icu")?;
    let h = w16(d, 0);
    let map = |k: usize| w32(d, h + w32(d, h) + k * 4);
    let mut tree = 0;
    if let Some(p) = of {
        let (p, mut i, mut at) = (p as usize, 1, 0);
        for _ in 0..map(0) { let (a, b) = (map(i), map(i + 1)); if (a..b).contains(&p) { at = map(i + 3 + (p - a) * 2); break; } i += 2 + (b - a) * 2; }
        if at == 0 { return None; }
        tree = map(at);
    }
    crate::gfx::words::find(d, h + w32(d, h + 4) + tree, name.bytes().filter(|c| !matches!(c, b'-' | b'_' | b' ' | 9..=13)).map(|c| c.to_ascii_lowercase())).map(|v| v as u32)
}
/// What Unicode calls a character (unames.icu); None for what has no name, as control characters. A name is made of words that many of them share and of single letters
pub fn name(c: u32) -> Option<String> {
    let d = part("unames.icu")?;
    let d = &d[w16(d, 0)..];
    let text = |o: usize| { crate::mem::at(d, o, 64); &d[o..o + d[o..].iter().position(|b| *b == 0).unwrap()] };
    let done = |v: Vec<u8>| String::from_utf8(v).ok().filter(|s| !s.is_empty());
    // large blocks follow a rule: some words and the number of the character, or a piece for each place, out of so many
    let (n, mut o) = (w32(d, w32(d, 12)), w32(d, 12) + 4);
    for _ in 0..n {
        let (from, to, many) = (w32(d, o) as u32, w32(d, o + 4) as u32, d[o + 9] as usize);
        if (from..=to).contains(&c) {
            if d[o + 8] == 0 { return Some(format!("{}{c:0many$X}", std::str::from_utf8(text(o + 12)).ok()?)); }
            let (mut k, mut which) = ((c - from) as usize, vec![(0, 0); many]);
            for i in (0..many).rev() { let f = w16(d, o + 12 + i * 2); which[i] = (k % f, f); k /= f; }
            let mut at = o + 12 + many * 2;
            let mut v = text(at).to_vec(); at += v.len() + 1;
            for (k, f) in which { for i in 0..f { let t = text(at); at += t.len() + 1; if i == k { v.extend(t); } } }
            return done(v);
        }
        o += w16(d, o + 10);
    }
    // the others lie in groups of 32. First their lengths: half a byte, or, from 12 on, two bits of it and the next one
    let g = w32(d, 4) + 2;
    let (mut lo, mut hi) = (0, w16(d, g - 2));
    while lo < hi { let m = (lo + hi) / 2; if w16(d, g + m * 6) < c as usize >> 5 { lo = m + 1; } else { hi = m; } }
    if lo == w16(d, g - 2) || w16(d, g + lo * 6) != c as usize >> 5 { return None; }
    let s = w32(d, 8) + (w16(d, g + lo * 6 + 2) << 16 | w16(d, g + lo * 6 + 4));
    crate::mem::at(d, s, 1024.min(d.len() - s));
    let (mut half, mut at, mut len) = (0, 0, 0);
    let mut next = || { half += 1; let b = d[s + (half - 1) / 2] as usize; if half & 1 == 1 { b >> 4 } else { b & 15 } };
    for i in 0..32 { let a = next(); let l = if a < 12 { a } else { ((a & 3) << 4 | next()) + 12 }; if i < c & 31 { at += l; } else if i == c & 31 { len = l; } }
    let (s, mut i, mut v) = (&d[s + (half + 1) / 2 + at..][..len], 0, vec![]);
    while i < len {
        let mut k = s[i] as usize; i += 1;
        let mut w = if k < w16(d, 16) { w16(d, 18 + k * 2) } else { 0xffff };
        if w == 0xfffe && i < len { k = k << 8 | s[i] as usize; i += 1; w = w16(d, 18 + k * 2); }
        // behind it come older names
        if w == 0xffff { if k == b';' as usize { break; } v.push(k as u8); } else { v.extend(text(w32(d, 0) + w)); }
    }
    done(v)
}
/// The character with this name
pub fn called(s: &str) -> Option<u32> {
    let (s, d) = (s.to_ascii_uppercase(), part("unames.icu")?);
    let is = |c: &u32| name(*c).as_deref() == Some(s.as_str());
    if let Some(c) = s.rsplit('-').next().and_then(|n| u32::from_str_radix(n, 16).ok()).filter(is) { return Some(c); }
    let g = w16(d, 0) + w32(d, w16(d, 0) + 4);
    (0..w16(d, g)).flat_map(|i| { let a = (w16(d, g + 2 + i * 6) as u32) << 5; a..a + 32 }).chain(0xac00..=0xd7a3).find(is)
}
/// What a pattern can ask of a character, for `has`: a kind, a script or a property that says yes or no, or a property and its value (`Script`, `Greek`)
pub fn property(name: &str, value: Option<&str>) -> Option<(u32, u32)> {
    let (p, v) = match value {
        Some(v) => { let p = match named(name, None)? { 0x1005 => KINDS, p => p }; (p, named(v, Some(p)).or_else(|| if p == ORDER { v.parse().ok() } else { None })?) }
        None => [KINDS, SCRIPT].iter().find_map(|p| Some((*p, named(name, Some(*p))?))).or_else(|| Some((named(name, None).filter(|p| *p < 65)?, 1)))?,
    };
    (p == KINDS || says(65, p).is_some()).then_some((p, v))
}
pub fn has(c: u32, p: u32, v: u32) -> bool {
    // ICU has no gap in its numbers for the kinds
    if p == KINDS { let k = kind(c) as u32; return v >> (k - (k > 17) as u32) & 1 != 0; }
    says(c, p) == Some(v)
}
/// What a property says of a character, in ICU's numbers; None for a property that nobody can ask for here
fn says(c: u32, p: u32) -> Option<u32> {
    let bits = |k: usize, at: u32, n: u32| (word(c, k) >> at) as u32 & (1 << n) - 1;
    let way = |at: u32| ICU.get().map_or(0, |i| (i.ways.get(c) >> at) as u32 & 1);
    let k = kind(c);
    let seen = c > 32 && !matches!(k, 0 | 12..=15 | 19);
    Some(match p {
        2 => way(11),
        3 => way(12),
        20 => way(10),
        22 => (case(c) == 1) as u32,
        30 => (case(c) == 2) as u32,
        44 => (k == 9 || is(c, ALPHABETIC)) as u32,
        45 => (k == 12 || c == 9) as u32,
        46 => seen as u32,
        47 => (seen || k == 12) as u32,
        48 => (k == 9 || letter(c).map_or(false, |v| v < 16)) as u32,
        49 => (case(c) != 0) as u32,
        50 => ignorable(c) as u32,
        62 => (0x1f1e6..0x1f200).contains(&c) as u32,
        0..=64 => match BITS[p as usize] { 99 => return None, b => bits(1 + b as usize / 32, b as u32 % 32, 1) },
        0x1000 => way_icu(c) as u32,
        BLOCK => bits(0, 8, 9),
        ORDER => order(c) as u32,
        0x1003 => bits(2, 0, 5),
        0x1004 => bits(0, 17, 3),
        0x1008 => bits(2, 20, 6),
        SCRIPT => script_no(c) as u32,
        0x1012 => bits(2, 5, 5),
        0x1013 => bits(2, 15, 5),
        0x1014 => bits(2, 10, 5),
        _ => return None,
    })
}

/// Another kind of table that ICU has, with a number for every character; `last`: how many entries it has, `high`: where one number holds for all that follow
#[derive(Clone, Copy)]
struct Trie { d: &'static [u8], ix: usize, data: usize, wide: bool, high: u32, last: usize, small: bool }
impl Trie {
    fn new(d: &'static [u8], t: usize) -> Trie { let o = w16(d, t + 4); let n = w16(d, t + 6); Trie { d, ix: t + 16, data: t + 16 + n * 2, wide: o & 7 == 0, high: (w16(d, t + 14) as u32) << 9, last: (o & 0xf000) << 4 | w16(d, t + 8), small: o >> 6 & 3 != 0 } }
    fn get(&self, c: u32) -> usize {
        let ix = |i: usize| w16(self.d, self.ix + i * 2);
        let c = c as usize;
        let i = if c < if self.small { 0x1000 } else { 0x10000 } { ix(c >> 6) + (c & 63) } else if c as u32 >= self.high { self.last - 2 } else {
            let b = ix(ix((c >> 14) + if self.small { 64 } else { 1020 }) + (c >> 9 & 31));
            let k = c >> 4 & 31;
            (if b & 0x8000 == 0 { ix(b + k) } else { let b = (b & 0x7fff) + (k & !7) + (k >> 3); let k = k & 7; ix(b) << (2 + 2 * k) & 0x30000 | ix(b + 1 + k) }) + (c & 15)
        };
        if self.wide { w16(self.d, self.data + i * 2) } else { crate::mem::at(self.d, self.data + i, 1); self.d[self.data + i] as usize }
    }
}
/// What is only asked for scripts that need more than one letter behind the other. `form`: how letters are put together and taken apart (nfc.nrm): its table, where the lists are, and the numbers that
/// part the kinds from each other. `india`: which part of a syllable a sign is, and on which side of the letter it stands (ulayout.icu)
struct More { form: Trie, list: usize, maybe: usize, lim: [usize; 5], d: &'static [u8], place: Trie, role: Trie }
static MORE: OnceLock<Option<More>> = OnceLock::new();
static DATA: OnceLock<&'static [u8]> = OnceLock::new();
fn more() -> Option<&'static More> {
    MORE.get_or_init(|| {
        let of = |n: &str| { let d = part(n)?; Some((d, w16(d, 0))) };
        let ((n, h), (l, i)) = (of("nfc.nrm")?, of("ulayout.icu")?);
        let ix = |k: usize| w32(n, h + k * 4);
        // yes and no, no and no, their end, maybe, and those of the first that have no list
        let lim = [ix(10), ix(11), ix(12), ix(13), ix(14)];
        let maybe = h + ix(1);
        Some(More { form: Trie::new(n, h + ix(0)), maybe, list: maybe + (0xfc00 - lim[3]), lim, d: n, place: Trie::new(l, i + w32(l, i) * 4), role: Trie::new(l, i + w32(l, i + 4)) })
    }).as_ref()
}
/// The order of marks on one letter: 0 for everything that is none
pub fn order(c: u32) -> u8 {
    if c < 0x300 { return 0; }
    let Some(m) = more() else { return 0 };
    let n = m.form.get(c);
    if n >= 0xfc00 { return (n >> 1) as u8; }
    if n < m.lim[1] || n >= m.lim[2] { return 0; }
    let p = m.list + (n & !1);
    if w16(m.d, p) & 0x80 != 0 { w16(m.d, p - 2) as u8 } else { 0 }
}
/// A letter as the two that it is made of; the second one is 0 if it is only another way to write the first
pub fn split(c: u32) -> Option<(u32, u32)> {
    if c < 0xc0 { return None; }
    if (0xac00..0xd7a4).contains(&c) { let s = c - 0xac00; return Some(if s % 28 == 0 { (0x1100 + s / 588, 0x1161 + s % 588 / 28) } else { (c - s % 28, 0x11a7 + s % 28) }); }
    let m = more()?;
    let n = m.form.get(c);
    if n < m.lim[0] || n >= m.lim[3] { return None; }
    if n >= m.lim[2] { return Some(((c as i32 + (n >> 3) as i32 - (m.lim[3] >> 3) as i32 + 65) as u32, 0)); }
    let p = m.list + (n & !1);
    let f = w16(m.d, p);
    let mut t: Vec<u16> = (0..f & 31).map(|i| w16(m.d, p + 2 + i * 2) as u16).collect();
    if f & 0x40 != 0 {
        // the first step alone lies in front of it
        let q = p - 2 - if f & 0x80 != 0 { 2 } else { 0 };
        let r = w16(m.d, q);
        if r <= 31 { t = (0..r).map(|i| w16(m.d, q - r * 2 + i * 2) as u16).collect(); } else { t.splice(..2, [r as u16]); }
    }
    let mut i = char::decode_utf16(t).map(|c| c.map_or(0xfffd, |c| c as u32));
    Some((i.next()?, i.next().unwrap_or(0)))
}
/// Two letters as one
pub fn join(a: u32, b: u32) -> Option<u32> {
    if (0x1100..0x1113).contains(&a) && (0x1161..0x1176).contains(&b) { return Some(0xac00 + ((a - 0x1100) * 21 + b - 0x1161) * 28); }
    if (0xac00..0xd7a4).contains(&a) && (a - 0xac00) % 28 == 0 && (0x11a8..0x11c3).contains(&b) { return Some(a + b - 0x11a7); }
    let m = more()?;
    let n = m.form.get(a);
    if n <= 2 || n >= 0xfc00 || n >= m.lim[4] && n < m.lim[3] { return None; }
    let mut p = if n >= m.lim[3] { m.maybe + (n - m.lim[3]) } else { m.list + (n & !1) };
    if n >= m.lim[0] && n < m.lim[3] { p += 2 + (w16(m.d, p) & 31) * 2; }
    let (key, low) = if b < 0x3400 { ((b << 1) as usize, None) } else { (0x3400 + ((b >> 9) as usize & !1), Some((b << 6) as usize & 0xffc0)) };
    loop {
        let f = w16(m.d, p);
        let three = f & 1 != 0;
        if f & 0x7ffe == key {
            match low {
                None => return Some((if three { w16(m.d, p + 2) << 16 | w16(m.d, p + 4) } else { w16(m.d, p + 2) }) as u32 >> 1),
                Some(l) => { let g = w16(m.d, p + 2); if g & 0xffc0 == l { return Some(((g & 63) << 16 | w16(m.d, p + 4)) as u32 >> 1); } if g & 0xffc0 > l { return None; } }
            }
        } else if f & 0x7ffe > key { return None; }
        if f & 0x8000 != 0 { return None; }
        p += if three { 6 } else { 4 };
    }
}
/// The part that a sign has in a syllable, in ICU's numbers (UIndicSyllabicCategory), and where it stands (UIndicPositionalCategory)
pub fn role(c: u32) -> u8 { more().map_or(0, |m| m.role.get(c) as u8) }
pub fn place(c: u32) -> u8 { more().map_or(0, |m| m.place.get(c) as u8) }
/// The scripts by ICU's numbers, four letters each
const SCRIPTS: &str = "ZyyyZinhArabArmnBengBopoCherCoptCyrlDsrtDevaEthiGeorGothGrekGujrGuruHaniHangHebrHiraKndaKanaKhmrLaooLatnMlymMongMymrOgamItalOryaRunrSinhSyrcTamlTeluThaaThaiTibtCansYiiiTglgHanoBuhdTagbBraiCprtLimbLinbOsmaShawTaleUgarHrktBugiGlagKharSyloTaluTfngXpeoBaliBatkBlisBrahChamCirtCyrsEgydEgyhEgypGeokHansHantHmngHungIndsJavaKaliLatfLatgLepcLinaMandMayaMeroNkooOrkhPermPhagPhnxPlrdRoroSaraSyreSyrjSyrnTengVaiiVispXsuxZxxxZzzzCariJpanLanaLyciLydiOlckRjngSaurSgnwSundMoonMteiArmiAvstCakmKoreKthiManiPhliPhlpPhlvPrtiSamrTavtZmthZsymBamuLisuNkgbSarbBassDuplElbaGranKpelLomaMendMercNarbNbatPalmSindWaraAfakJurcMrooNshuShrdSoraTakrTangWoleHluwKhojTirhAghbMahjAhomHatrModiMultPaucSiddAdlmBhksMarcNewaOsgeHanbJamoZsyeGonmSoyoZanbDogrGongMakaMedfRohgSogdSogoElymHmnpNandWchoChrsDiakKitsYezi";
pub type Script = [u8; 4];
pub const COMMON: Script = *b"Zyyy";
pub const INHERITED: Script = *b"Zinh";
/// The script that a character belongs to
pub fn script(c: u32) -> Script { let n = script_no(c) * 4; SCRIPTS.as_bytes().get(n..n + 4).map_or(COMMON, |s| s.try_into().unwrap()) }
fn script_no(c: u32) -> usize {
    let Some(i) = ICU.get() else { return 0 };
    let x = word(c, 0) & 0xf0_00ff;
    let k = x >> 12 & 0x300 | x & 255;
    match x { 0..=0x3f_ffff => k, 0x40_0000..=0x7f_ffff => 0, 0x80_0000..=0xbf_ffff => 1, _ => w16(i.words.0, i.exts + k * 2) }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn characters() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        open(Box::leak(std::fs::read(format!("{p}/apex/com.android.i18n/etc/icu/icudt66l.dat")).unwrap().into_boxed_slice())).unwrap();
        // the short table for the first characters says the same as the big one
        for c in 0..128 { let k = ICU.get().unwrap().kinds.get(c) as u8 & 31; assert_eq!(kind(c), if k > 16 { k + 1 } else { k }, "{c}"); }
        for (c, k) in [('Ä', 1), ('ß', 2), ('ǅ', 3), ('ʰ', 4), ('字', 5), ('\u{301}', 6), ('٣', 9), ('Ⅷ', 10), ('½', 11), ('\u{2028}', 13), ('\u{200d}', 16), ('–', 20), ('€', 26), ('😀', 28), ('«', 29), ('»', 30)] { assert_eq!(kind(c as u32), k, "{c}"); }
        assert_eq!((kind(0xe000), kind(0xd800), kind(0x378)), (18, 19, 0));
        assert_eq!((digit(0x104a0, 10), digit('٣' as u32, 10), digit('z' as u32, 36), digit('Ｆ' as u32, 16), digit('²' as u32, 10), digit('9' as u32, 8)), (0, 3, 35, 15, -1, -1));
        assert_eq!((numeric('½' as u32), numeric('Ⅻ' as u32), numeric('萬' as u32), numeric('x' as u32), numeric('.' as u32)), (-2, 12, 10000, 33, -1));
        assert_eq!(number('⅓' as u32), Some(1. / 3.));
        for (c, w) in [('a', 0), ('א', 1), ('ا', 2), ('1', 3), ('+', 4), ('$', 5), ('٣', 6), (',', 7), ('\u{301}', 8), ('\n', 10), ('\t', 11), (' ', 12), ('!', 13), ('\u{202b}', 16), ('\u{2068}', 21)] { assert_eq!(way(c as u32), w, "{c}"); }
        for (a, b) in [('(', ')'), ('»', '«'), ('≤', '≥'), ('⟨', '⟩'), ('a', 'a'), ('∈', '∋'), ('∌', '∉')] { assert_eq!(mirror(a as u32), b as u32, "{a}"); }
        assert_eq!(['س', 'ا', '\u{64e}', 'א', '\u{200d}', 'ء'].map(|c| joins(c as u32)), [2, 1, 3, 0, 2, 0]);
        assert!(mirrored('(' as u32) && mirrored('≤' as u32) && !mirrored('a' as u32));
        for (c, l, u, t) in [('Ä', 'ä', 'Ä', 'Ä'), ('ß', 'ß', 'ß', 'ß'), ('ǆ', 'ǆ', 'Ǆ', 'ǅ'), ('İ', 'i', 'İ', 'İ'), ('ᾳ', 'ᾳ', 'ᾼ', 'ᾼ'), ('Ω', 'ω', 'Ω', 'Ω'), ('ÿ', 'ÿ', 'Ÿ', 'Ÿ'), ('字', '字', '字', '字'), ('𐐀', '𐐨', '𐐀', '𐐀'), ('Ა', 'ა', 'Ა', 'Ა'), ('ა', 'ა', 'Ა', 'ა')] { let c = c as u32; assert_eq!((lower(c), upper(c), title(c)), (l as u32, u as u32, t as u32), "{c:x}"); }
        assert!(is('字' as u32, IDEOGRAPHIC) && is('\u{345}' as u32, ALPHABETIC) && is(0xe0100, IGNORABLE) && is(0x85, SPACE) && !is('1' as u32, ID_START) && is('1' as u32, ID_PART));
        for (c, n) in [('l' as u32, "LATIN SMALL LETTER L"), (0x3b1, "GREEK SMALL LETTER ALPHA"), (0xad, "SOFT HYPHEN"), (0x4e00, "CJK UNIFIED IDEOGRAPH-4E00"), (0xac00, "HANGUL SYLLABLE GA"), (0xac01, "HANGUL SYLLABLE GAG"), (0xd7a3, "HANGUL SYLLABLE HIH"), (0x1f600, "GRINNING FACE"), (0x17000, "TANGUT IDEOGRAPH-17000"), (0x2f800, "CJK COMPATIBILITY IDEOGRAPH-2F800")] { assert_eq!((name(c).as_deref(), called(&n.to_lowercase())), (Some(n), Some(c))); }
        assert_eq!((name(7), name(0xe000), name(0x378), name(0x10ffff), called("nothing of this kind")), (None, None, None, None, None));
        assert_eq!((case('ª' as u32), case('Ⅷ' as u32), case('ǅ' as u32), wide('字' as u32), wide('ﾊ' as u32)), (1, 2, 3, 5, 2));
    }
    #[test]
    fn scripts() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        open(Box::leak(std::fs::read(format!("{p}/apex/com.android.i18n/etc/icu/icudt66l.dat")).unwrap().into_boxed_slice()));
        assert_eq!(['a', 'я', 'ب', 'क', '1', '\u{301}', 'ー', '漢', '한', '\u{951}'].map(|c| script(c as u32)), [*b"Latn", *b"Cyrl", *b"Arab", *b"Deva", COMMON, INHERITED, COMMON, *b"Hani", *b"Hang", INHERITED]);
        assert_eq!((order(0x301), order(0x323), order(0x94d), order(0x651), order('a' as u32), order(0xe48)), (230, 220, 9, 33, 0, 107));
        assert_eq!((split('é' as u32), split('ế' as u32), split(0x958), split('한' as u32), split(0x212b), split('x' as u32)), (Some(('e' as u32, 0x301)), Some(('ê' as u32, 0x301)), Some((0x915, 0x93c)), Some(('하' as u32, 0x11ab)), Some(('Å' as u32, 0)), None));
        assert_eq!((join('e' as u32, 0x301), join(0x9c7, 0x9be), join(0x915, 0x93c), join('하' as u32, 0x11ab), join('b' as u32, 0x301)), (Some('é' as u32), Some(0x9cb), None, Some('한' as u32), None));
        assert_eq!((role(0x915), role(0x94d), role(0x93f), place(0x93f), place(0x941), role('a' as u32)), (5, 31, 34, 4, 1, 0));
    }
}
