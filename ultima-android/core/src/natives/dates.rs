// Parts follow ICU (Unicode License), see NOTICE
//! How a language writes a date or a time of which only the parts are named ("yMMMd", "jm"): ICU's DateTimePatternGenerator.
//! Every pattern of the language is a candidate; the nearest one is taken and its fields are made as long as asked for.
use super::bundle::*;
use super::world::Tag;

/// letter, field, kind (above 0: a number, so its length counts), shortest length
const KINDS: &[(u8, u8, i32, u8)] = {
    const NARROW: i32 = -0x101; const SHORTER: i32 = -0x102; const SHORT: i32 = -0x103; const LONG: i32 = -0x104; const NUM: i32 = 0x100;
    &[(b'G', 0, SHORT, 1), (b'G', 0, LONG, 4), (b'G', 0, NARROW, 5), (b'y', 1, NUM, 1), (b'Y', 1, NUM + 16, 1), (b'u', 1, NUM + 32, 1), (b'r', 1, NUM + 48, 1), (b'U', 1, SHORT, 1), (b'U', 1, LONG, 4), (b'U', 1, NARROW, 5),
     (b'Q', 2, NUM, 1), (b'Q', 2, SHORT, 3), (b'Q', 2, LONG, 4), (b'Q', 2, NARROW, 5), (b'q', 2, NUM + 16, 1), (b'q', 2, SHORT - 16, 3), (b'q', 2, LONG - 16, 4), (b'q', 2, NARROW - 16, 5),
     (b'M', 3, NUM, 1), (b'M', 3, SHORT, 3), (b'M', 3, LONG, 4), (b'M', 3, NARROW, 5), (b'L', 3, NUM + 16, 1), (b'L', 3, SHORT - 16, 3), (b'L', 3, LONG - 16, 4), (b'L', 3, NARROW - 16, 5), (b'l', 3, NUM + 16, 1),
     (b'w', 4, NUM, 1), (b'W', 5, NUM, 1), (b'E', 6, SHORT, 1), (b'E', 6, LONG, 4), (b'E', 6, NARROW, 5), (b'E', 6, SHORTER, 6), (b'c', 6, NUM + 32, 1), (b'c', 6, SHORT - 32, 3), (b'c', 6, LONG - 32, 4), (b'c', 6, NARROW - 32, 5), (b'c', 6, SHORTER - 32, 6),
     (b'e', 6, NUM + 16, 1), (b'e', 6, SHORT - 16, 3), (b'e', 6, LONG - 16, 4), (b'e', 6, NARROW - 16, 5), (b'e', 6, SHORTER - 16, 6), (b'd', 9, NUM, 1), (b'g', 9, NUM + 16, 1), (b'D', 7, NUM, 1), (b'F', 8, NUM, 1),
     (b'a', 10, SHORT, 1), (b'a', 10, LONG, 4), (b'a', 10, NARROW, 5), (b'b', 10, SHORT - 16, 1), (b'b', 10, LONG - 16, 4), (b'b', 10, NARROW - 16, 5), (b'B', 10, SHORT - 48, 1), (b'B', 10, LONG - 48, 4), (b'B', 10, NARROW - 48, 5),
     (b'H', 11, NUM + 160, 1), (b'k', 11, NUM + 176, 1), (b'h', 11, NUM, 1), (b'K', 11, NUM + 16, 1), (b'J', 11, NUM + 80, 1), (b'j', 11, NUM + 96, 1), (b'C', 11, NUM + 112, 1), (b'm', 12, NUM, 1), (b's', 13, NUM, 1), (b'A', 13, NUM + 16, 1), (b'S', 14, NUM, 1),
     (b'v', 15, SHORT - 32, 1), (b'v', 15, LONG - 32, 4), (b'z', 15, SHORT, 1), (b'z', 15, LONG, 4), (b'Z', 15, NARROW - 16, 1), (b'Z', 15, LONG - 16, 4), (b'Z', 15, SHORT - 16, 5), (b'O', 15, SHORT - 16, 1), (b'O', 15, LONG - 16, 4),
     (b'V', 15, SHORT - 16, 1), (b'V', 15, LONG - 16, 2), (b'V', 15, LONG - 17, 3), (b'V', 15, LONG - 18, 4), (b'X', 15, NARROW - 16, 1), (b'X', 15, SHORT - 16, 2), (b'X', 15, LONG - 16, 4), (b'x', 15, NARROW - 16, 1), (b'x', 15, SHORT - 16, 2), (b'x', 15, LONG - 16, 4)]
};
const FIELDS: usize = 16;
const YEAR: usize = 1; const MONTH: usize = 3; const WEEKDAY: usize = 6; const PART: usize = 10; const HOUR: usize = 11; const MINUTE: usize = 12; const SECOND: usize = 13; const FRACTION: usize = 14;
/// What the parts that are added are called in the data, by field
const APPEND: [&str; FIELDS] = ["Era", "Year", "Quarter", "Month", "Week", "", "Day-Of-Week", "", "", "Day", "", "Hour", "Minute", "Second", "", "Timezone"];
const NAMES: [&str; FIELDS] = ["era", "year", "quarter", "month", "week", "weekOfMonth", "weekday", "dayOfYear", "weekdayOfMonth", "day", "dayperiod", "hour", "minute", "second", "", "zone"];

/// The row that a field such as MMM belongs to
fn row(f: &str) -> Option<&'static (u8, u8, i32, u8)> {
    let c = *f.as_bytes().first()?;
    if !c.is_ascii_alphabetic() { return None; }
    KINDS.iter().filter(|k| k.0 == c).take_while(|k| k.3 == 1 || k.3 as usize <= f.len()).last()
}
/// Letters that are the same and beside each other are one piece, every other character is one alone
fn pieces(p: &str) -> Vec<&str> {
    let mut v: Vec<&str> = vec![];
    let (mut from, mut last) = (0, '\0');
    for (i, c) in p.char_indices() { if i > 0 && !(c == last && c.is_ascii_alphabetic()) { v.push(&p[from..i]); from = i; } last = c; }
    if from < p.len() { v.push(&p[from..]); }
    v.truncate(50);
    v
}
/// Fields one by one; what stands in quotes comes with them in one piece
fn parts(p: &str) -> Vec<String> {
    let v = pieces(p);
    let (mut out, mut i) = (vec![], 0);
    while i < v.len() {
        if v[i] != "'" { out.push(v[i].to_string()); i += 1; continue; }
        let mut q = String::from("'");
        i += 1;
        while i < v.len() { q += v[i]; if v[i] == "'" { if v.get(i + 1) == Some(&"'") { q.push('\''); i += 1; } else { i += 1; break; } } i += 1; }
        out.push(q);
    }
    out
}

/// Which fields there are, for each of them its letter and length
#[derive(Clone, PartialEq, Default)]
struct Skeleton { kind: [i32; FIELDS], own: [(u8, u8); FIELDS], base: [(u8, u8); FIELDS] }
impl Skeleton {
    fn of(p: &str) -> Skeleton {
        let mut s = Skeleton::default();
        for f in parts(p) {
            let Some(k) = row(&f) else { continue };
            let i = k.1 as usize;
            (s.own[i], s.base[i], s.kind[i]) = ((k.0, f.len() as u8), (k.0, k.3), if k.2 > 0 { k.2 + f.len() as i32 } else { k.2 });
        }
        // twelve hours need the half of the day, 24 do not
        if s.own[HOUR].1 != 0 {
            if matches!(s.own[HOUR].0, b'h' | b'K') { if s.own[PART].1 == 0 { (s.own[PART], s.base[PART], s.kind[PART]) = ((b'a', 1), (b'a', 1), -0x103); } } else { (s.own[PART], s.base[PART], s.kind[PART]) = Default::default(); }
        }
        s
    }
    fn first(&self) -> u8 { self.base.iter().find(|b| b.1 != 0).map_or(0, |b| b.0) }
    fn mask(&self) -> u32 { (0..FIELDS).filter(|i| self.kind[*i] != 0).map(|i| 1 << i).sum() }
}
/// `given`: the skeleton came with the pattern, it was not made from it
struct Known { sk: Skeleton, pattern: String, given: bool }
/// How far a pattern is from what is asked for, and the fields that it does not have or has beside
struct Near { missing: u32, extra: u32 }

struct Patterns<'a> { c: &'a Chain, all: Vec<Known>, date_time: String, hour: u8, /* the first of the allowed ones, such as hB */ first: String, decimal: String }
impl Patterns<'_> {
    fn add(&mut self, p: &str, given: Option<&str>, over: bool) {
        let sk = Skeleton::of(given.unwrap_or(p));
        let c = sk.first();
        if c == 0 { return; }
        if let Some(k) = self.all.iter().find(|k| k.sk.base == sk.base) { if (!k.given || given.is_some() && !over) && !over { return; } }
        if let Some(k) = self.all.iter().find(|k| k.sk.first() == c && k.sk.own == sk.own) { if !over || given.is_some() && k.given { return; } }
        match self.all.iter_mut().find(|k| k.sk.base == sk.base && k.sk.kind == sk.kind) { Some(k) => { k.pattern = p.into(); k.given = given.is_some(); } None => self.all.push(Known { sk, pattern: p.into(), given: given.is_some() }) }
    }
    /// The nearest pattern when only the fields in `mask` count
    fn nearest(&self, want: &Skeleton, mask: u32) -> (&Known, Near) {
        let (mut best, mut at, mut near) = (i32::MAX, 0, Near { missing: 0, extra: 0 });
        for (i, k) in self.all.iter().enumerate() {
            let (mut far, mut n) = (0, Near { missing: 0, extra: 0 });
            for f in 0..FIELDS {
                let (a, b) = (if mask >> f & 1 != 0 { want.kind[f] } else { 0 }, k.sk.kind[f]);
                if a == b { continue; }
                far += if a == 0 { n.extra |= 1 << f; 0x10000 } else if b == 0 { n.missing |= 1 << f; 0x1000 } else { (a - b).abs() };
            }
            if far < best { (best, at, near) = (far, i, n); if far == 0 { break; } }
        }
        let c = self.all[at].sk.first();
        (self.all.iter().find(|k| k.sk.first() == c && k.sk.own == self.all[at].sk.own).unwrap(), near)
    }
    /// The fields of a pattern as long as they are wanted. `fraction`: the parts of a second follow it; `bare`: J, an hour without its half of the day
    fn fit(&self, p: &str, given: Option<&Skeleton>, want: &Skeleton, fraction: bool, bare: bool) -> String {
        let mut out = String::new();
        for f in parts(p) {
            let Some(k) = row(&f) else { out += &f; continue };
            let i = k.1 as usize;
            if fraction && i == SECOND { out += &f; out += &self.decimal; let (c, n) = want.own[FRACTION]; out.extend((0..n).map(|_| c as char)); continue; }
            if want.kind[i] == 0 { out += &f; continue; }
            let (c, mut n) = (want.own[i].0, want.own[i].1 as usize);
            if c == b'E' && n < 3 { n = 3; }
            let as_is = matches!(i, HOUR | MINUTE | SECOND) || given.map_or(false, |g| g.own[i].1 as usize == n || (k.2 > 0) != (g.kind[i] > 0));
            if as_is { n = f.len(); }
            let c = if i == HOUR && bare { self.hour } else if matches!(i, HOUR | MONTH | WEEKDAY) || i == YEAR && c != b'Y' { f.as_bytes()[0] } else { c };
            out.extend((0..n).map(|_| c as char));
        }
        out
    }
    /// A pattern for the fields in `mask`; one that no pattern has together with the others is added behind it
    fn build(&self, want: &Skeleton, mask: u32, bare: bool) -> String {
        if mask == 0 { return String::new(); }
        let (k, mut near) = self.nearest(want, mask);
        let given = k.given.then_some(&k.sk);
        let mut out = self.fit(&k.pattern, given, want, false, bare);
        const FRACTIONS: u32 = 1 << SECOND | 1 << FRACTION;
        if near.missing & FRACTIONS == 1 << FRACTION && mask & FRACTIONS == FRACTIONS { out = self.fit(&out, given, want, true, bare); near.missing &= !(1 << FRACTION); }
        // (one of them: ICU stops there, whatever else is missing)
        if near.missing != 0 {
            let was = near.missing;
            let (k, near) = self.nearest(want, was);
            let more = self.fit(&k.pattern, k.given.then_some(&k.sk), want, false, bare);
            let top = (31 - (was & !near.missing).max(1).leading_zeros()) as usize;
            let how = if APPEND[top].is_empty() { None } else { self.c.text(&format!("calendar/gregorian/appendItems/{}", APPEND[top])) }.unwrap_or_else(|| "{0} \u{251c}{2}: {1}\u{2524}".into());
            // (of the names that all languages have in common ICU finds only this one)
            let name = match NAMES[top] { "" => None, "day" => self.c.text("fields/day/dn"), n => self.c.own(&format!("fields/{n}/dn")) }.unwrap_or_else(|| format!("F{top}"));
            out = fill(&how, &[&out, &more, &format!("'{name}'")]);
        }
        out
    }
}
/// {0}, {1} ... in a pattern
pub fn fill(p: &str, v: &[&str]) -> String {
    let mut out = String::new();
    let (mut it, mut quoted) = (p.chars().peekable(), false);
    while let Some(c) = it.next() {
        match c {
            '\'' if it.peek() == Some(&'\'') => { it.next(); out.push('\''); }
            '\'' if quoted => quoted = false,
            '\'' if matches!(it.peek(), Some('{' | '}')) => quoted = true,
            '{' if !quoted => { let n: String = it.by_ref().take_while(|c| *c != '}').collect(); out += n.parse::<usize>().ok().and_then(|i| v.get(i)).unwrap_or(&""); }
            _ => out.push(c),
        }
    }
    out
}
/// The pattern of a language for the parts `sk`
pub fn best(d: Data, sk: &str, t: &Tag, other: &str) -> String {
    let c = Chain::open(d, "", &t.id(), other);
    let kind = t.calendar(d);
    let of = |i: usize| c.find(&format!("calendar/{kind}/DateTimePatterns/{i}")).or_else(|| c.find(&format!("calendar/gregorian/DateTimePatterns/{i}"))).and_then(|n| n.first()).unwrap_or_default();
    // which hours the region counts in
    let time = plain(d, "supplementalData").and_then(|s| s.get("timeData"));
    let (l, _, r) = if t.lang.is_empty() || t.region.is_empty() { t.likely(d) } else { (t.lang.clone(), String::new(), t.region.clone()) };
    let r = if r.is_empty() { "001".to_string() } else { r };
    let hours = time.and_then(|x| x.get(&format!("{l}_{r}")).or_else(|| x.get(&r)));
    let first = hours.and_then(|h| h.get("allowed")).and_then(|a| a.first()).unwrap_or_else(|| "H".into());
    let hour = hours.and_then(|h| h.get("preferred")).and_then(|p| p.text()).unwrap_or_else(|| first.clone()).as_bytes().first().copied().unwrap_or(b'H');
    let mut p = Patterns { c: &c, all: vec![], date_time: of(8), hour, first, decimal: super::world::Digits::of(d, t, &c).symbol(&c, "decimal") };
    for x in ["G", "y", "Q", "M", "w", "W", "E", "D", "F", "d", "a", "H", "m", "s", "S", "v"] { p.add(x, None, false); }
    for i in 0..4 { p.add(&of(i + 4), None, false); p.add(&of(i), None, false); }
    let own = c.text("calendar/default").unwrap_or_else(|| "gregorian".into());
    let own = t.key("ca").map_or(own, |_| kind.clone());
    let mut seen: Vec<String> = vec![];
    for (n, root) in c.all(&format!("calendar/{own}/availableFormats")) {
        for i in 0..n.len() {
            let Some(k) = n.name(i) else { continue };
            if seen.iter().any(|s| s == k) { continue; }
            seen.push(k.into());
            // (weeks have a table instead of a text, and a phone makes nothing of it)
            p.add(&n.nth(i).and_then(|v| v.text()).unwrap_or_default(), Some(k), !root);
        }
    }
    // they are looked through by the first letter of what they are for
    p.all.sort_by_key(|k| { let c = k.sk.first(); (c.is_ascii_lowercase(), c) });
    // j, J and C stand for the hours of the region
    let (mut want, mut bare, mut quoted) = (String::new(), false, false);
    let mut it = sk.chars().peekable();
    while let Some(x) = it.next() {
        if x == '\'' { quoted = !quoted; continue; }
        if quoted { continue; }
        match x {
            'j' | 'C' => {
                let mut more = 0;
                while it.peek() == Some(&x) { it.next(); more += 1; }
                let h = if x == 'j' { p.hour as char } else { p.first.chars().next().unwrap_or('h') };
                let part = if x == 'C' { p.first.chars().nth(1).unwrap_or('a') } else { 'a' };
                if !matches!(h, 'H' | 'k') { want.extend((0..if more < 2 { 1 } else { 3 + more / 2 }).map(|_| part)); }
                want.extend((0..1 + more % 2).map(|_| h));
            }
            'J' => { want.push('H'); bare = true; }
            _ => want.push(x),
        }
    }
    let want = Skeleton::of(&want);
    let (k, near) = p.nearest(&want, u32::MAX);
    if near.missing == 0 && near.extra == 0 { return p.fit(&k.pattern, k.given.then_some(&k.sk), &want, false, bare); }
    let need = want.mask();
    const DATE: u32 = (1 << PART) - 1;
    let (date, time) = (p.build(&want, need & DATE, bare), p.build(&want, need & !DATE, bare));
    if date.is_empty() { time } else if time.is_empty() { date } else { fill(&p.date_time, &[&time, &date]) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields() {
        assert_eq!(parts("d 'de' MMMM y"), ["d", " ", "'de'", " ", "MMMM", " ", "y"]);
        assert_eq!(parts("h 'o''clock' a"), ["h", " ", "'o''clock'", " ", "a"]);
        assert_eq!((row("MMM").unwrap().2, row("M").unwrap().2, row("MMMMMM").unwrap().3, row("年").is_none()), (-0x103, 0x100, 5, true));
        assert_eq!(fill("{1}, {0}", &["a", "b"]), "b, a");
        assert_eq!(fill("{1} 'um' {0} o''x '{'", &["a", "b"]), "b 'um' a o'x {");
    }
}
