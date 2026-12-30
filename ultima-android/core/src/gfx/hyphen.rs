// Parts follow Android (Apache-2.0), see NOTICE
//! Where words may be cut in the middle: at soft hyphens, and in English by the patterns of TeX, as Android does it. Android has patterns for other
//! languages, too; the image has none of them.
/// What a cut does to the letters before and behind it, by the numbers of `Paint`
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Edit { pub end: u8, pub start: u8 }
const DATA: &str = include_str!("hyph-en-us.txt");

/// What is written at the end of a line that ends between these two characters: the writing says that. In some of India nothing is.
fn edit(a: u32, b: u32) -> Edit {
    let end = match b {
        0x530..=0x58f => 3, 0x590..=0x5ff => 4, 0x1400..=0x167f | 0x18b0..=0x18ff => 5, 0xb80..=0xbff | 0xc00..=0xd7f => 0,
        // letters that hold on to each other go on doing so
        0x620..=0x6ff if (0x620..=0x6ff).contains(&a) && !matches!(a, 0x621..=0x625 | 0x627 | 0x629 | 0x62f..=0x632 | 0x648 | 0x671..=0x673 | 0x675..=0x677 | 0x688..=0x699 | 0x6c0 | 0x6c3..=0x6cb | 0x6cd | 0x6cf | 0x6d2 | 0x6d3 | 0x6d5) => return Edit { end: 6, start: 2 },
        _ => 2,
    };
    Edit { end, start: 0 }
}
/// What is written instead: (before the text, behind it, does it take the place of the last letter). `has`: is it in the font?
pub fn written(e: Edit, has: &dyn Fn(u32) -> bool) -> (&'static [u16], &'static [u16], bool) {
    let dash: &[u16] = if has(0x2010) { &[0x2010] } else { &[0x2d] };
    let or = |c: u32, s: &'static [u16]| if has(c) { s } else { dash };
    (match e.start { 1 => dash, 2 => &[0x200d], _ => &[] },
        match e.end { 1 | 2 => dash, 3 => or(0x58a, &[0x58a]), 4 => or(0x5be, &[0x5be]), 5 => or(0x1400, &[0x1400]), 6 => if has(0x2010) { &[0x200d, 0x2010] } else { &[0x200d, 0x2d] }, _ => &[] }, e.end == 1)
}

/// Where the lines with the patterns begin; made when the first word is looked for
struct Table { at: Box<[u16]> }
static mut TABLE: Option<Table> = None;
#[allow(static_mut_refs)]
fn table() -> &'static Table {
    unsafe { TABLE.get_or_insert_with(|| {
        let mut o = 0;
        Table { at: DATA.split_inclusive('\n').filter_map(|l| { let k = o; o += l.len(); if l.starts_with('%') { None } else { Some(k as u16) } }).collect() }
    }) }
}
/// Letter `n` of the pattern at `o`, 0 behind its end
fn letter(o: u16, n: usize) -> u8 { DATA.as_bytes()[o as usize..].iter().copied().take_while(|c| *c != b'\n').filter(|c| !c.is_ascii_digit()).nth(n).unwrap_or(0) }
/// Places in a word of small letters where the patterns allow a cut
fn english(w: &[u8]) -> Vec<bool> {
    let all = &table().at;
    let mut s = Vec::with_capacity(w.len() + 2);
    s.push(b'.'); s.extend_from_slice(w); s.push(b'.');
    let mut v = vec![0u8; s.len() + 1];
    for i in 0..s.len() {
        // all patterns that begin like the text from here on, one letter after the other
        let (mut a, mut b) = (0, all.len());
        for n in 0..s.len() - i {
            let c = s[i + n];
            let l = a + all[a..b].partition_point(|o| letter(*o, n) < c);
            b = l + all[l..b].partition_point(|o| letter(*o, n) == c);
            a = l;
            if a == b { break; }
            // the shortest one comes first
            if letter(all[a], n + 1) != 0 { continue; }
            let mut k = i;
            for x in DATA.as_bytes()[all[a] as usize..].iter().take_while(|c| **c != b'\n') { if x.is_ascii_digit() { v[k] = v[k].max(x - b'0'); } else { k += 1; } }
        }
    }
    // two letters stay before it, and three behind it
    (0..w.len()).map(|k| k >= 2 && k + 3 <= w.len() && v[k + 1] & 1 == 1).collect()
}
/// Places (units from the beginning of `t`) where this word may be cut. `lang`: 1 for English. A word with soft hyphens is cut only there.
pub fn cuts(t: &[u16], lang: u8) -> Vec<(usize, Edit)> {
    if t.contains(&0xad) {
        return (1..t.len()).filter(|k| t[k - 1] == 0xad && *k > 1 && t[*k] != 0xad && t[*k] > 32).map(|k| (k, edit(t[k - 2] as u32, t[k] as u32))).collect();
    }
    if lang != 1 { return vec![]; }
    let is = |c: &u16| *c < 128 && (*c as u8).is_ascii_alphabetic();
    let Some(a) = t.iter().position(is) else { return vec![] };
    let b = t.iter().rposition(is).unwrap() + 1;
    if b - a < 5 || b - a > 45 || !t[a..b].iter().all(is) || t[..a].iter().chain(&t[b..]).any(|c| *c >= 128 && !(0x2000..0x2070).contains(c)) { return vec![]; }
    let w: Vec<u8> = t[a..b].iter().map(|c| (*c as u8).to_ascii_lowercase()).collect();
    english(&w).into_iter().enumerate().filter(|x| x.1).map(|(k, _)| (a + k, Edit { end: 2, start: 0 })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cut(s: &str, lang: u8) -> String {
        let t: Vec<u16> = s.encode_utf16().collect();
        let c = cuts(&t, lang);
        let mut o = String::new();
        for (i, x) in t.iter().enumerate() { if c.iter().any(|c| c.0 == i) { o.push('-'); } o.push(char::from_u32(*x as u32).unwrap()); }
        o
    }
    #[test]
    fn words() {
        // as TeX does it, and its exceptions
        for (a, b) in [("hyphenation", "hy-phen-ation"), ("Hyphenation, ", "Hy-phen-ation, "), ("associate", "as-so-ciate"), ("table", "ta-ble"), ("project", "project"), ("computer", "com-puter"), ("algorithm", "al-go-rithm"), ("don't", "don't"), ("naïvely", "naïvely"), ("cat", "cat"), ("(typography)", "(ty-pog-ra-phy)")] { assert_eq!(cut(a, 1), b); }
        assert_eq!(cut("hyphenation", 0), "hyphenation");
        assert_eq!(cut("ab\u{ad}computer", 1), "ab\u{ad}-computer");
        assert_eq!(cuts(&[0x641, 0xad, 0x642], 0), [(2, Edit { end: 6, start: 2 })]);
        assert_eq!(cuts(&[0x5d0, 0xad, 0x5d1], 0), [(2, Edit { end: 4, start: 0 })]);
    }
}
