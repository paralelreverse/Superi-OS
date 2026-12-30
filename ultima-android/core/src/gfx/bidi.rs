//! Which way each part of a text runs, if both directions are in it: the algorithm of Unicode (UAX #9).
use crate::uchar;

// the kinds of characters that count for it, in the numbers of uchar::run
const L: u8 = 0; const R: u8 = 1; const AL: u8 = 2; const EN: u8 = 3; const ES: u8 = 4; const ET: u8 = 5; const AN: u8 = 6; const CS: u8 = 7; const NSM: u8 = 8; const BN: u8 = 9; const B: u8 = 10; const S: u8 = 11; const WS: u8 = 12; const ON: u8 = 13;
const LRE: u8 = 14; const LRO: u8 = 15; const RLE: u8 = 16; const RLO: u8 = 17; const PDF: u8 = 18; const LRI: u8 = 19; const RLI: u8 = 20; const FSI: u8 = 21; const PDI: u8 = 22;

/// What a text is as a whole, and what to do if it says that itself
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Base { Left, Right, /* what the first letter says, or else this */ Ask(bool) }

/// The end of each isolate that begins at a character
fn matching(k: &[u8]) -> Vec<usize> {
    let (mut m, mut open) = (vec![usize::MAX; k.len()], vec![]);
    for (i, t) in k.iter().enumerate() { match *t { LRI | RLI | FSI => open.push(i), PDI => if let Some(o) = open.pop() { m[o] = i; m[i] = o; }, B => open.clear(), _ => {} } }
    m
}
/// Does the first letter outside of isolates run from right to left?
fn first(k: &[u8], m: &[usize], mut i: usize, e: usize) -> Option<bool> {
    while i < e { match k[i] { L => return Some(false), R | AL => return Some(true), LRI | RLI | FSI => { if m[i] == usize::MAX { return None; } i = m[i]; } B => return None, _ => {} } i += 1; }
    None
}
/// Each character's level: even ones run from left to right, odd ones from right to left. The first number is that of the whole.
pub fn levels(c: &[u32], base: Base) -> (u8, Vec<u8>) {
    let kinds: Vec<u8> = c.iter().map(|c| uchar::run(*c)).collect();
    let m = matching(&kinds);
    let whole = match base { Base::Left => 0, Base::Right => 1, Base::Ask(or) => first(&kinds, &m, 0, c.len()).unwrap_or(or) as u8 };
    let mut k = kinds.clone();
    let mut lv = vec![whole; c.len()];
    // orders in the text: embeddings, overrides and isolates
    let mut st: Vec<(u8, u8, bool)> = vec![(whole, ON, false)];
    let (mut deep, mut lost, mut valid) = (0u32, 0u32, 0u32);
    for i in 0..c.len() {
        let top = *st.last().unwrap();
        let next = |odd: bool| if odd { (top.0 + 1) | 1 } else { (top.0 + 2) & !1 };
        match kinds[i] {
            t @ (LRE | LRO | RLE | RLO) => {
                lv[i] = top.0;
                k[i] = BN;
                let n = next(matches!(t, RLE | RLO));
                if n <= 125 && deep == 0 && lost == 0 { st.push((n, match t { LRO => L, RLO => R, _ => ON }, false)); } else if deep == 0 { lost += 1; }
            }
            t @ (LRI | RLI | FSI) => {
                lv[i] = top.0;
                if top.1 != ON { k[i] = top.1; }
                let odd = t == RLI || t == FSI && first(&kinds, &m, i + 1, if m[i] == usize::MAX { c.len() } else { m[i] }) == Some(true);
                let n = next(odd);
                if n <= 125 && deep == 0 && lost == 0 { valid += 1; st.push((n, ON, true)); } else { deep += 1; }
            }
            PDI => {
                if deep > 0 { deep -= 1; } else if valid > 0 { lost = 0; while !st.last().unwrap().2 { st.pop(); } st.pop(); valid -= 1; }
                let top = *st.last().unwrap();
                lv[i] = top.0;
                if top.1 != ON { k[i] = top.1; }
            }
            PDF => { k[i] = BN; if deep == 0 { if lost > 0 { lost -= 1; } else if !top.2 && st.len() > 1 { st.pop(); } } lv[i] = st.last().unwrap().0.min(top.0); }
            B => { lv[i] = whole; st.truncate(1); (deep, lost, valid) = (0, 0, 0); }
            BN => lv[i] = top.0,
            _ => { lv[i] = top.0; if top.1 != ON { k[i] = top.1; } }
        }
    }
    // what is not there for the rules: orders and characters without a direction
    let gone: Vec<bool> = k.iter().map(|k| *k == BN).collect();
    // parts of one level, and an isolate's surroundings belong together
    let there: Vec<usize> = (0..c.len()).filter(|i| !gone[*i]).collect();
    let mut runs: Vec<Vec<usize>> = vec![];
    for i in &there { match runs.last_mut() { Some(r) if lv[r[r.len() - 1]] == lv[*i] && kinds[r[r.len() - 1]] != B => r.push(*i), _ => runs.push(vec![*i]) } }
    let opens = |i: usize| matches!(kinds[i], LRI | RLI | FSI) && m[i] != usize::MAX;
    let mut chains: Vec<Vec<usize>> = vec![];
    for r in runs {
        if kinds[r[0]] == PDI && m[r[0]] != usize::MAX { if let Some(q) = chains.iter_mut().find(|q| { let l = q[q.len() - 1]; opens(l) && m[l] == r[0] }) { q.extend(r); continue; } }
        chains.push(r);
    }
    let edge = |a: u8, b: u8| if a.max(b) & 1 != 0 { R } else { L };
    let was = lv.clone();
    for q in &chains {
        let (a, z) = (q[0], q[q.len() - 1]);
        let l = was[a];
        let before = there.partition_point(|i| *i < a).checked_sub(1).map_or(whole, |i| was[there[i]]);
        let after = if matches!(kinds[z], LRI | RLI | FSI) { whole } else { there.get(there.partition_point(|i| *i <= z)).map_or(whole, |i| was[*i]) };
        chain(c, q, &mut k, &kinds, l, edge(before, l), edge(after, l));
        for i in q { lv[*i] += match (l & 1, k[*i]) { (0, R) => 1, (0, AN | EN) => 2, (1, L | AN | EN) => 1, _ => 0 }; }
    }
    // what is not there goes with what is before it
    for i in 0..c.len() { if gone[i] { lv[i] = if i > 0 { lv[i - 1] } else { whole }; } }
    // spaces at the end, before tabs and between paragraphs stand as the whole does
    let mut end = true;
    for i in (0..c.len()).rev() { match kinds[i] { B | S => { lv[i] = whole; end = true; } WS | LRI | RLI | FSI | PDI | BN | LRE | LRO | RLE | RLO | PDF => if end { lv[i] = whole; }, _ => end = false } }
    (whole, lv)
}
/// The rules for numbers, brackets and everything that has no direction of its own, for one part of the text
fn chain(c: &[u32], q: &[usize], k: &mut [u8], kinds: &[u8], level: u8, sos: u8, eos: u8) {
    let n = q.len();
    let mut last = sos;
    for i in q { if k[*i] == NSM { k[*i] = last; } last = if matches!(k[*i], LRI | RLI | FSI | PDI) { ON } else { k[*i] }; }
    let mut strong = sos;
    for i in q { match k[*i] { L | R => strong = k[*i], AL => { strong = AL; } EN if strong == AL => k[*i] = AN, _ => {} } }
    for i in q { if k[*i] == AL { k[*i] = R; } }
    for j in 1..n.max(1) - 1 { let (a, b, d) = (k[q[j - 1]], k[q[j]], k[q[j + 1]]); if a == d && (a == EN && matches!(b, ES | CS) || a == AN && b == CS) { k[q[j]] = a; } }
    let mut j = 0;
    while j < n {
        if k[q[j]] != ET { j += 1; continue; }
        let e = (j..n).find(|x| k[q[*x]] != ET).unwrap_or(n);
        let to = if j > 0 && k[q[j - 1]] == EN || e < n && k[q[e]] == EN { EN } else { ON };
        for i in &q[j..e] { k[*i] = to; }
        j = e;
    }
    let mut strong = sos;
    for i in q { match k[*i] { ES | CS | ET => k[*i] = ON, L | R => strong = k[*i], EN if strong == L => k[*i] = L, _ => {} } }
    // brackets
    let own = if level & 1 != 0 { R } else { L };
    let dir = |k: u8| match k { L => Some(L), R | EN | AN => Some(R), _ => None };
    let one = |c: u32| match c { 0x2329 => 0x3008, 0x232a => 0x3009, c => c };
    let (mut open, mut pairs) = (vec![], vec![]);
    for j in 0..n {
        if k[q[j]] != ON { continue; }
        match uchar::bracket(c[q[j]]) {
            1 => { if open.len() == 63 { break; } open.push((one(uchar::mirror(c[q[j]])), j)); }
            2 => if let Some(p) = open.iter().rposition(|o| o.0 == one(c[q[j]])) { pairs.push((open[p].1, j)); open.truncate(p); }
            _ => {}
        }
    }
    pairs.sort_unstable();
    for (a, b) in pairs {
        let (mut same, mut other) = (false, false);
        for i in &q[a + 1..b] { match dir(k[*i]) { Some(d) if d == own => same = true, Some(_) => other = true, None => {} } }
        let to = if same { own } else if other { if q[..a].iter().rev().find_map(|i| dir(k[*i])).unwrap_or(sos) != own { own ^ 1 } else { own } } else { continue };
        for x in [a, b] { k[q[x]] = to; for i in &q[x + 1..] { if kinds[*i] == NSM { k[*i] = to; } else { break; } } }
    }
    // the rest goes with its neighbours if they agree, and otherwise with the part
    let mut j = 0;
    while j < n {
        if dir(k[q[j]]).is_some() { j += 1; continue; }
        let e = (j..n).find(|x| dir(k[q[*x]]).is_some()).unwrap_or(n);
        let a = if j > 0 { dir(k[q[j - 1]]).unwrap() } else { sos };
        let b = if e < n { dir(k[q[e]]).unwrap() } else { eos };
        for i in &q[j..e] { k[*i] = if a == b { a } else { own }; }
        j = e;
    }
}
/// The parts of a text in the order in which they are seen, from left to right: from, to, is it from right to left?
pub fn parts(c: &[u32], base: Base) -> Vec<(usize, usize, bool)> {
    let (_, l) = levels(c, base);
    let mut v: Vec<(usize, usize, u8)> = vec![];
    for (i, l) in l.iter().enumerate() { match v.last_mut() { Some(p) if p.2 == *l => p.1 = i + 1, _ => v.push((i, i + 1, *l)) } }
    let top = v.iter().map(|p| p.2).max().unwrap_or(0);
    for l in (1..=top).rev() { let mut i = 0; while i < v.len() { if v[i].2 < l { i += 1; continue; } let e = (i..v.len()).find(|j| v[*j].2 < l).unwrap_or(v.len()); v[i..e].reverse(); i = e; } }
    let mut o: Vec<(usize, usize, bool)> = vec![];
    for (a, b, l) in v { let back = l & 1 != 0; match o.last_mut() { Some(p) if p.2 == back && !back && p.1 == a => p.1 = b, Some(p) if p.2 == back && back && b == p.0 => p.0 = a, _ => o.push((a, b, back)) } }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    fn known() -> bool { std::env::var("TINYDROID_SYS").map_or(false, |p| { uchar::open(Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice())); true }) }
    /// Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn directions() {
        if !known() { return; }
        let p = |s: &str, b| parts(&s.chars().map(|c| c as u32).collect::<Vec<_>>(), b);
        let ask = Base::Ask(false);
        assert_eq!(p("abc", ask), [(0, 3, false)]);
        assert_eq!(p("שלום 12", ask), [(5, 7, false), (0, 5, true)]);
        assert_eq!(p("a שלום b", ask), [(0, 2, false), (2, 6, true), (6, 8, false)]);
        assert_eq!(p("a (שלום) 1.5", ask), [(0, 3, false), (3, 7, true), (7, 12, false)]);
        assert_eq!(p("שלום a", Base::Left), [(0, 4, true), (4, 6, false)]);
        assert_eq!(p("abc", Base::Right), [(0, 3, false)]);
    }
    /// All that Unicode has to say about it: TINYDROID_BIDI=<BidiCharacterTest.txt of Unicode 13>
    #[test]
    fn unicode() {
        let Ok(f) = std::env::var("TINYDROID_BIDI") else { return };
        if !known() { return; }
        let (mut n, mut bad) = (0, 0);
        for l in std::fs::read_to_string(f).unwrap().lines() {
            let x: Vec<&str> = l.split(';').collect();
            if l.starts_with('#') || x.len() < 5 { continue; }
            let c: Vec<u32> = x[0].split(' ').map(|h| u32::from_str_radix(h, 16).unwrap()).collect();
            let (w, v) = levels(&c, match x[1] { "0" => Base::Left, "1" => Base::Right, _ => Base::Ask(false) });
            n += 1;
            if w.to_string() != x[2] || !x[3].split(' ').zip(&v).all(|(a, b)| a == "x" || a == b.to_string()) { bad += 1; if bad < 10 { println!("{l}: {w} {v:?}"); } }
        }
        println!("{n} lines, {bad} wrong");
        assert_eq!(bad, 0);
    }
}
