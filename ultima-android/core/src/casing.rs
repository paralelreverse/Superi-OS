// Parts follow ICU (Unicode License), see NOTICE
//! Capitals and small letters of whole texts. Turkish, Lithuanian and Greek have rules of their own, and they are those of ICU.

/// `lang`: two letters. Halves of a pair that stand alone stay as they are.
pub fn turn(old: &[u16], up: bool, lang: &str) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::with_capacity(old.len());
    let mut run = String::new();
    let end = |run: &mut String, v: &mut Vec<u16>| {
        if run.is_empty() { return; }
        let t = match (lang, up) { ("tr" | "az", _) => turkish(run, up), ("lt", _) => lithuanian(run, up), ("el", true) => greek(run), (_, true) => run.to_uppercase(), _ => run.to_lowercase() };
        v.extend(t.encode_utf16());
        run.clear();
    };
    for c in char::decode_utf16(old.iter().copied()) { match c { Ok(c) => run.push(c), Err(e) => { end(&mut run, &mut v); v.push(e.unpaired_surrogate()); } } }
    end(&mut run, &mut v);
    v
}
/// Marks that are drawn above a letter, and marks at all
fn above(c: char) -> bool { matches!(c, '\u{300}'..='\u{314}' | '\u{33d}'..='\u{344}' | '\u{346}' | '\u{34a}'..='\u{34c}' | '\u{350}'..='\u{352}' | '\u{357}' | '\u{35b}' | '\u{363}'..='\u{36f}') }
fn mark(c: char) -> bool { matches!(c, '\u{300}'..='\u{36f}') }
/// Does a mark above follow, with nothing but other marks between?
fn follows(s: &str, want: impl Fn(char) -> bool) -> bool { for c in s.chars() { if want(c) { return true; } if !mark(c) || above(c) { return false; } } false }
/// There is an i with a dot and one without.
fn turkish(s: &str, up: bool) -> String {
    if up { return s.chars().map(|c| if c == 'i' { 'İ' } else { c }).collect::<String>().to_uppercase(); }
    let mut o = String::with_capacity(s.len());
    let mut i = false;
    for (at, c) in s.char_indices() {
        // I and a dot above it are one letter
        if c == '\u{307}' && i { i = false; continue; }
        let dot = c == 'I' && follows(&s[at + 1..], |c| c == '\u{307}');
        o.push(match c { 'I' if !dot => 'ı', 'I' | 'İ' => 'i', _ => c });
        i = dot || i && mark(c) && !above(c);
    }
    o.to_lowercase()
}
/// The dot of an i stays when an accent is put on it.
fn lithuanian(s: &str, up: bool) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    let mut soft = false;
    for (at, c) in s.char_indices() {
        if up {
            if c == '\u{307}' && soft { soft = false; continue; }
            soft = matches!(c, 'i' | 'j' | 'į' | '\u{268}' | '\u{1e2d}' | '\u{1ecb}' | '\u{456}' | '\u{458}' | '\u{249}' | '\u{2b2}' | '\u{3f3}' | '\u{1d62}' | '\u{1d96}' | '\u{1da4}' | '\u{1da8}' | '\u{29d}' | '\u{2071}' | '\u{2c7c}') || soft && mark(c) && !above(c);
            o.push(c);
            continue;
        }
        match c {
            'I' | 'J' | 'Į' if follows(&s[at + c.len_utf8()..], above) => { o.extend(c.to_lowercase()); o.push('\u{307}'); }
            'Ì' => o += "i\u{307}\u{300}", 'Í' => o += "i\u{307}\u{301}", 'Ĩ' => o += "i\u{307}\u{303}",
            _ => o.push(c),
        }
    }
    if up { o.to_uppercase() } else { o.to_lowercase() }
}

/// What a Greek letter has on it
#[derive(Clone, Copy, Default)]
struct Greek { up: u32, vowel: bool, accent: bool, two: bool, below: u32 }
fn letter(c: char) -> Option<Greek> {
    let c = c as u32;
    let g = |up: char| Greek { up: up as u32, vowel: matches!(up, 'Α' | 'Ε' | 'Η' | 'Ι' | 'Ο' | 'Υ' | 'Ω'), ..Default::default() };
    let on = |up: char| Greek { accent: true, ..g(up) };
    let two = |g: Greek| Greek { two: true, ..g };
    Some(match c {
        0x386 | 0x3ac => on('Α'), 0x388 | 0x3ad => on('Ε'), 0x389 | 0x3ae => on('Η'), 0x38a | 0x3af => on('Ι'), 0x38c | 0x3cc => on('Ο'), 0x38e | 0x3cd => on('Υ'), 0x38f | 0x3ce => on('Ω'),
        0x390 => two(on('Ι')), 0x3b0 => two(on('Υ')), 0x3aa | 0x3ca => two(g('Ι')), 0x3ab | 0x3cb => two(g('Υ')), 0x2126 => g('Ω'),
        // a letter of its own with accents, and signs
        0x37a => Greek { up: 0x37a, ..Default::default() }, 0x3d2 | 0x3d3 => Greek { up: 0x3d2, ..Default::default() }, 0x3d4 => Greek { up: 0x3d2, two: true, ..Default::default() },
        // (Coptic)
        0x3e2..=0x3ef => return None,
        0x370..=0x3ff => { let x = char::from_u32(c)?; if !x.is_alphabetic() { return None; } let u = x.to_uppercase().next()?; if u as u32 > 0x3ff { return None; } g(u) }
        0x1f00..=0x1fff => {
            let x = char::from_u32(c)?;
            if !x.is_alphabetic() { return None; }
            let (row, col) = (c >> 4 & 15, c & 15);
            let base = match row { 0 | 8 | 11 => 'Α', 1 => 'Ε', 2 | 9 | 12 => 'Η', 3 | 13 => 'Ι', 4 => 'Ο', 5 | 14 => 'Υ', 6 | 10 | 15 => 'Ω', _ => ['Α', 'Ε', 'Η', 'Ι', 'Ο', 'Υ', 'Ω'][(col / 2) as usize] };
            let base = match c { 0x1fbe => 'Ι', 0x1fc8 | 0x1fc9 => 'Ε', 0x1ff8 | 0x1ff9 => 'Ο', 0x1fe4 | 0x1fe5 | 0x1fec => 'Ρ', _ => base };
            let mut o = g(base);
            o.accent = match row { 0..=6 | 8..=10 => col & 7 >= 2, 7 => true, _ => matches!(c, 0x1fb2 | 0x1fb4 | 0x1fb6 | 0x1fb7 | 0x1fba | 0x1fbb | 0x1fc2 | 0x1fc4 | 0x1fc6..=0x1fcb | 0x1fd2 | 0x1fd3 | 0x1fd6 | 0x1fd7 | 0x1fda | 0x1fdb | 0x1fe2 | 0x1fe3 | 0x1fe6 | 0x1fe7 | 0x1fea | 0x1feb | 0x1ff2 | 0x1ff4 | 0x1ff6..=0x1ffb) };
            o.two = matches!(c, 0x1fd2 | 0x1fd3 | 0x1fd7 | 0x1fe2 | 0x1fe3 | 0x1fe7);
            o.below = matches!(c, 0x1f80..=0x1faf | 0x1fb2..=0x1fb4 | 0x1fb7 | 0x1fbc | 0x1fc2..=0x1fc4 | 0x1fc7 | 0x1fcc | 0x1ff2..=0x1ff4 | 0x1ff7 | 0x1ffc) as u32;
            o
        }
        _ => return None,
    })
}
/// Is there a letter with two cases next to it, with only marks between?
fn cased(c: char) -> Option<bool> { if crate::uchar::ignorable(c as u32) { None } else { Some(crate::uchar::case(c as u32) != 0) } }
/// Capitals have no accents, except for the word "or".
fn greek(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut o = String::with_capacity(s.len());
    let (mut i, mut word, mut accent) = (0, false, false);
    while i < c.len() {
        let was = (word, accent);
        accent = false;
        word = cased(c[i]).unwrap_or(word);
        let Some(mut g) = letter(c[i]) else { o.extend(c[i].to_uppercase()); i += 1; continue };
        i += 1;
        // the second vowel is spoken alone when the first one had the accent
        if g.vowel && was.1 && matches!(g.up, 0x399 | 0x3a5) { g.two = true; }
        let mut apart = false;
        while i < c.len() {
            match c[i] { '\u{300}'..='\u{303}' | '\u{311}' | '\u{342}' => g.accent = true, '\u{308}' => apart = true, '\u{344}' => { apart = true; g.accent = true; } '\u{345}' => g.below += 1, '\u{304}' | '\u{306}' | '\u{313}' | '\u{314}' | '\u{343}' => {} _ => break }
            i += 1;
        }
        accent = g.vowel && g.accent && !g.two;
        let alone = g.up == 0x397 && g.accent && g.below == 0 && !was.0 && !c[i..].iter().find_map(|x| cased(*x)).unwrap_or(false);
        if !alone && (g.two || apart) && matches!(g.up, 0x399 | 0x3a5) && g.two { (g.up, g.two, apart) = (if g.up == 0x399 { 0x3aa } else { 0x3ab }, false, false); }
        o.extend(char::from_u32(g.up));
        if g.two || apart { o.push('\u{308}'); }
        if alone { o.push('\u{301}'); }
        o.extend((0..g.below).map(|_| 'Ι'));
    }
    o
}
#[cfg(test)]
mod tests {
    use super::*;
    fn say(s: &str, up: bool, l: &str) -> String { String::from_utf16_lossy(&turn(&s.encode_utf16().collect::<Vec<_>>(), up, l)) }
    #[test]
    fn languages() {
        assert_eq!((say("istanbul ı", true, "tr"), say("ISTANBUL İ I\u{307}", false, "tr"), say("Iİ", false, "en")), ("İSTANBUL I".into(), "ıstanbul i i".into(), "ii\u{307}".into()));
        assert_eq!((say("Ì I\u{301} J", false, "lt"), say("i\u{307}\u{300}", true, "lt")), ("i\u{307}\u{300} i\u{307}\u{301} j".into(), "I\u{300}".into()));
        assert_eq!((say("άλφα μαΐου ρόιδο", true, "el"), say("ΟΔΟΣ", false, "el"), say("x\u{390}", true, "el")), ("ΑΛΦΑ ΜΑΪΟΥ ΡΟΪΔΟ".into(), "οδος".into(), "XΪ".into()));
        assert_eq!(turn(&[0x78, 0xd800, 0x79], true, "en"), [0x58, 0xd800, 0x59]);
    }
    /// Lines of code points, turned by each language: TINYDROID_SYS=<image> TINYDROID_CASES=<file>
    #[test]
    fn compare() {
        let (Ok(p), Ok(f)) = (std::env::var("TINYDROID_SYS"), std::env::var("TINYDROID_CASES")) else { return };
        crate::uchar::open(Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice())).unwrap();
        for l in std::fs::read_to_string(f).unwrap().lines() {
            let u: Vec<u16> = l.split(' ').map(|x| u16::from_str_radix(x, 16).unwrap()).collect();
            let hex = |v: Vec<u16>| v.iter().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(" ");
            for g in ["en", "tr", "lt", "el"] { println!("{l}\t{g}\t{}|{}", hex(turn(&u, false, g)), hex(turn(&u, true, g))); }
        }
    }
}
