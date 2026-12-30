// Parts follow HarfBuzz (Old MIT licence), see NOTICE
//! What a script needs so that its letters look right: which features of a font are applied, in which order, and which signs change
//! their places before. The rules for it are those that Microsoft has written down for each script and that HarfBuzz has made exact:
//! Arabic and its relatives, Hebrew, Thai and Lao, Korean, the scripts of India, Khmer, Burmese, and one set of rules for all others.
use super::font::Font;
use super::layout::*;
use super::script;
use super::syllables::Machine;
use crate::uchar::{self, Script};
use std::cell::RefCell;
use std::rc::Rc;

type Tag = [u8; 4];
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Plain, Arabic, Hebrew, Thai, Korean, India, Khmer, Burmese, All }
/// What happens after the lookups of a stage
#[derive(Clone, Copy, PartialEq, Debug)]
enum Then { Nothing, India1, India2, Khmer, Burmese, Clear, Reph, Pref, All }
struct Stage { looks: Vec<Look>, then: Then }
/// How texts of one script and language are shaped with one font
pub struct Plan { key: (Script, u8, bool, Option<Rc<Vec<(Tag, u32)>>>), t: Tables, kind: Kind, stages: Vec<Stage>, place: Vec<Look>, /* the bits of features that not all glyphs get */ bits: Vec<(Tag, u32)>, /* an Indian font of the old kind */ old: bool, marks: bool, /* its own forms of Arabic letters: no font has told */ simple: bool, pairs: Tag }
/// A glyph as it is drawn: the first character it is for, how far the next one is, where it is, in units of the font. `base`: the part of `adv` that is the width of the glyph
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaped { pub g: u16, pub cl: u32, pub adv: i32, pub base: i32, pub x: i32, pub y: i32 }

const ALL: u32 = 1;
/// Languages that fonts have special forms for: the tag, and what fonts call it. The place in the list is what a paint keeps.
pub const LANGUAGES: &[(&str, &Tag)] = &[("", b"dflt"), ("ur", b"URD "), ("sd", b"SND "), ("ks", b"KSH "), ("fa", b"FAR "), ("ps", b"PAS "), ("ug", b"UYG "), ("ku", b"KUR "), ("ckb", b"KUR "), ("mr", b"MAR "), ("ne", b"NEP "), ("sa", b"SAN "), ("hi", b"HIN "), ("bn", b"BEN "), ("as", b"ASM "),
    ("sr", b"SRB "), ("mk", b"MKD "), ("bg", b"BGR "), ("ro", b"ROM "), ("mo", b"MOL "), ("tr", b"TRK "), ("az", b"AZE "), ("pl", b"PLK "), ("ca", b"CAT "), ("nl", b"NLD "), ("vi", b"VIT "), ("ja", b"JAN "), ("ko", b"KOR "), ("zh-Hans", b"ZHS "), ("zh-Hant", b"ZHT "), ("zh-HK", b"ZHH "), ("ar", b"ARA "), ("he", b"IWR "), ("yi", b"JII "), ("dv", b"DIV "), ("or", b"ORI "), ("ta", b"TAM "), ("ml", b"MAL "), ("shn", b"SHN "), ("mnw", b"MON ")];
/// The place in that list of a language tag
pub fn language(t: &str) -> u8 {
    let t = crate::natives::world::Tag::parse(t);
    let l = if t.lang == "zh" { if t.region == "HK" || t.region == "MO" { "zh-HK" } else if t.script == "Hant" || t.region == "TW" && t.script.is_empty() { "zh-Hant" } else { "zh-Hans" } } else { &t.lang };
    LANGUAGES.iter().position(|x| x.0 == l).unwrap_or(0) as u8
}
/// What fonts call a script, the best name first
fn names(s: &Script) -> Vec<Tag> {
    let new = match s { b"Beng" => Some(b"bng2"), b"Deva" => Some(b"dev2"), b"Gujr" => Some(b"gjr2"), b"Guru" => Some(b"gur2"), b"Knda" => Some(b"knd2"), b"Mlym" => Some(b"mlm2"), b"Orya" => Some(b"ory2"), b"Taml" => Some(b"tml2"), b"Telu" => Some(b"tel2"), b"Mymr" => Some(b"mym2"), _ => None };
    let mut v = vec![];
    if let Some(n) = new { if n != b"mym2" { v.push([n[0], n[1], n[2], b'3']); } v.push(*n); }
    v.push(match s { b"Hira" => *b"kana", b"Laoo" => *b"lao ", b"Yiii" => *b"yi  ", b"Nkoo" => *b"nko ", b"Vaii" => *b"vai ", s => [s[0].to_ascii_lowercase(), s[1], s[2], s[3]] });
    v
}
/// Which rules a script has. `n`: what the font calls it
fn kind(s: &Script, n: Option<Tag>) -> Kind {
    let plain = n.map_or(true, |n| matches!(&n, b"DFLT" | b"dflt" | b"latn"));
    match s {
        b"Arab" => Kind::Arabic,
        b"Syrc" => if plain { Kind::Plain } else { Kind::Arabic },
        b"Thai" | b"Laoo" => Kind::Thai, b"Hang" => Kind::Korean, b"Hebr" => Kind::Hebrew, b"Khmr" => Kind::Khmer,
        b"Beng" | b"Deva" | b"Gujr" | b"Guru" | b"Knda" | b"Mlym" | b"Orya" | b"Taml" | b"Telu" => match n { Some(t) if matches!(&t, b"DFLT" | b"latn") => Kind::Plain, Some(t) if t[3] == b'3' => Kind::All, _ => Kind::India },
        b"Mymr" => if plain || n == Some(*b"mymr") { Kind::Plain } else { Kind::Burmese },
        b"Latn" | b"Grek" | b"Cyrl" | b"Hani" | b"Hira" | b"Kana" | b"Bopo" | b"Ethi" | b"Geor" | b"Armn" | b"Cher" | b"Cans" | b"Yiii" | b"Lisu" | b"Zyyy" | b"Zinh" | b"Thaa" | b"Samr" | b"Goth" | b"Copt" | b"Ogam" | b"Runr" => Kind::Plain,
        _ => match n { Some(t) if matches!(&t, b"DFLT" | b"latn") => Kind::Plain, _ => Kind::All },
    }
}
/// A script that is written from right to left
fn backwards(s: &Script) -> bool { matches!(s, b"Arab" | b"Hebr" | b"Syrc" | b"Thaa" | b"Nkoo" | b"Samr" | b"Mand" | b"Mend" | b"Adlm" | b"Rohg" | b"Phnx" | b"Lydi" | b"Khar" | b"Armi" | b"Prti" | b"Phli" | b"Phlp" | b"Avst" | b"Orkh" | b"Mani" | b"Palm" | b"Nbat" | b"Hatr" | b"Hung" | b"Sogd" | b"Sogo" | b"Elym" | b"Chrs" | b"Yezi" | b"Cprt" | b"Narb" | b"Sarb" | b"Merc" | b"Mero") }

/// A feature that is wanted. `all`: for every glyph; `n` and `j`: the two joiners are looked past; `syl`: only within a syllable
#[derive(Clone, Copy)]
struct Want { tag: Tag, all: bool, n: bool, j: bool, syl: bool, stage: usize, on: bool }
struct Maker { wants: Vec<Want>, then: Vec<Then> }
impl Maker {
    fn add(&mut self, tag: &Tag, all: bool, n: bool, j: bool, syl: bool) { let stage = self.then.len(); if self.wants.iter().any(|w| w.tag == *tag) { return; } self.wants.push(Want { tag: *tag, all, n, j, syl, stage, on: true }); }
    fn pause(&mut self, t: Then) { self.then.push(t); }
    fn set(&mut self, tag: &Tag, on: bool) { let stage = self.then.len(); match self.wants.iter_mut().find(|w| w.tag == *tag) { Some(w) => { w.on = on; if on { w.all = true; } } None if on => self.wants.push(Want { tag: *tag, all: true, n: true, j: true, syl: false, stage, on }), None => {} } }
}

impl Plan {
    fn new(f: &Font, s: &Script, lang: u8, back: bool, user: Option<Rc<Vec<(Tag, u32)>>>) -> Plan {
        let t = Tables::of(f);
        let u = |o| super::font::u16b(f.d, o) as usize;
        let tag = |o: usize| -> Tag { std::array::from_fn(|i| super::font::u8b(f.d, o + i)) };
        // the language's part of the script in both tables, and what the script is called there
        let find = |t: usize| -> (usize, Option<Tag>) {
            if t == 0 { return (0, None); }
            let l = t + u(t + 4);
            let of = |n: &Tag| (0..u(l)).map(|i| l + 2 + i * 6).find(|o| tag(*o) == *n).map(|o| l + u(o + 4));
            let own = names(s);
            let Some((s, n)) = own.iter().chain([b"DFLT", b"dflt", b"latn"]).find_map(|n| Some((of(n)?, *n))) else { return (0, None) };
            let want = LANGUAGES[lang as usize].1;
            let l = (0..u(s + 2)).map(|i| s + 4 + i * 6).find(|o| tag(*o) == *want).map(|o| s + u(o + 4)).or(match u(s) { 0 => None, o => Some(s + o) });
            (l.unwrap_or(0), Some(n))
        };
        let ((gs, name), (gp, _)) = (find(t.subst), find(t.place));
        let kind = kind(s, name);
        let mut m = Maker { wants: vec![], then: vec![] };
        m.add(b"rvrn", true, true, true, false);
        m.pause(Then::Nothing);
        if back { m.add(b"rtla", true, true, true, false); m.add(b"rtlm", false, true, true, false); } else { m.add(b"ltra", true, true, true, false); m.add(b"ltrm", true, true, true, false); }
        for t in [b"frac", b"numr", b"dnom"] { m.add(t, false, true, true, false); }
        match kind {
            Kind::Arabic => {
                for t in [b"ccmp", b"locl"] { m.add(t, true, true, false, false); }
                m.pause(Then::Nothing);
                for t in [b"isol", b"fina", b"fin2", b"fin3", b"medi", b"med2", b"init"] { m.add(t, false, true, false, false); m.pause(Then::Nothing); }
                m.add(b"rlig", true, true, false, false);
                if s == b"Arab" { m.pause(Then::Nothing); }
                m.add(b"calt", true, true, false, false);
                m.pause(Then::Nothing);
                for t in [b"liga", b"clig", b"mset"] { m.add(t, true, true, false, false); }
            }
            Kind::Korean => for t in [b"ljmo", b"vjmo", b"tjmo"] { m.add(t, false, true, true, false); },
            Kind::India => {
                for t in [b"locl", b"ccmp"] { m.add(t, true, true, true, true); }
                m.pause(Then::India1);
                for t in [b"nukt", b"akhn", b"rphf", b"rkrf", b"pref", b"blwf", b"abvf", b"half", b"pstf", b"vatu", b"cjct"] { m.add(t, matches!(t, b"nukt" | b"akhn" | b"rkrf" | b"vatu" | b"cjct"), false, false, true); m.pause(Then::Nothing); }
                *m.then.last_mut().unwrap() = Then::India2;
                m.add(b"init", false, false, false, true);
                for t in [b"pres", b"abvs", b"blws", b"psts", b"haln"] { m.add(t, true, false, false, true); }
            }
            Kind::Khmer => {
                m.pause(Then::Khmer);
                for t in [b"locl", b"ccmp"] { m.add(t, true, true, true, true); }
                for t in [b"pref", b"blwf", b"abvf", b"pstf", b"cfar"] { m.add(t, false, false, false, true); }
                m.pause(Then::Clear);
                for t in [b"pres", b"abvs", b"blws", b"psts"] { m.add(t, true, false, false, false); }
            }
            Kind::Burmese => {
                for t in [b"locl", b"ccmp"] { m.add(t, true, true, true, true); }
                m.pause(Then::Burmese);
                for t in [b"rphf", b"pref", b"blwf", b"pstf"] { m.add(t, true, true, false, true); m.pause(Then::Nothing); }
                m.pause(Then::Clear);
                for t in [b"pres", b"abvs", b"blws", b"psts"] { m.add(t, true, true, false, false); }
            }
            Kind::All => {
                for t in [b"locl", b"ccmp", b"nukt"] { m.add(t, true, true, true, true); }
                m.add(b"akhn", true, true, false, true);
                m.pause(Then::Nothing);
                m.add(b"rphf", false, true, false, true);
                m.pause(Then::Reph);
                m.add(b"pref", true, true, false, true);
                m.pause(Then::Pref);
                for t in [b"rkrf", b"abvf", b"blwf", b"half", b"pstf", b"vatu", b"cjct"] { m.add(t, true, true, false, true); }
                m.pause(Then::All);
                for t in [b"isol", b"init", b"medi", b"fina"] { m.add(t, false, true, true, false); }
                m.pause(Then::Nothing);
                for t in [b"abvs", b"blws", b"haln", b"pres", b"psts"] { m.add(t, true, true, false, false); }
            }
            _ => {}
        }
        for t in [b"abvm", b"blwm", b"ccmp", b"locl"] { m.add(t, true, true, true, false); }
        for t in [b"mark", b"mkmk"] { m.add(t, true, false, false, false); }
        for t in [b"rlig", b"calt", b"clig", b"curs", b"dist", b"kern", b"liga", b"rclt"] { m.add(t, true, true, true, false); }
        if let Some(v) = &user { for (t, on) in v.iter() { m.set(t, *on != 0); } }
        match kind { Kind::India => m.set(b"liga", false), Kind::Khmer => { m.set(b"liga", false); m.set(b"clig", true); } Kind::Korean => m.set(b"calt", false), _ => {} }
        m.pause(if kind == Kind::India { Then::Clear } else { Then::Nothing });
        // a bit for each feature that not everybody gets
        let mut bits = vec![];
        for w in &m.wants { if !w.all && w.on { bits.push((w.tag, 2u32 << bits.len())); } }
        let looks = |table: usize, l: usize, tag_: &Tag| -> Vec<usize> {
            if l == 0 { return vec![]; }
            let (fl, ll) = (table + u(table + 6), table + u(table + 8));
            let of = |i: usize| -> Vec<usize> { let r = fl + 2 + i * 6; let f = fl + u(r + 4); (0..u(f + 2)).map(|k| u(f + 4 + k * 2)).filter(|n| *n < u(ll)).collect() };
            if tag_ == b"\0\0\0\0" { let r = u(l + 2); return if r == 0xffff { vec![] } else { of(r) }; }
            (0..u(l + 4)).map(|i| u(l + 6 + i * 2)).find(|i| tag(fl + 2 + i * 6) == *tag_).map_or(vec![], of)
        };
        let gather = |table: usize, l: usize, stage: Option<usize>| -> Vec<Look> {
            let ll = if table == 0 { 0 } else { table + u(table + 8) };
            let mut v: Vec<(usize, Look)> = vec![];
            if stage.map_or(true, |s| s == 0) { for n in looks(table, l, b"\0\0\0\0") { v.push((n, Look { at: ll + u(ll + 2 + n * 2), mask: ALL, zwnj: true, zwj: true, syllable: false })); } }
            for w in m.wants.iter().filter(|w| w.on && stage.map_or(true, |s| s == w.stage)) {
                let mask = if w.all { ALL } else { bits.iter().find(|b| b.0 == w.tag).unwrap().1 };
                for n in looks(table, l, &w.tag) { v.push((n, Look { at: ll + u(ll + 2 + n * 2), mask, zwnj: w.n, zwj: w.j, syllable: w.syl && table == t.subst })); }
            }
            v.sort_by_key(|x| x.0);
            let mut o: Vec<(usize, Look)> = vec![];
            for (n, x) in v { match o.last_mut() { Some(p) if p.0 == n => { p.1.mask |= x.mask; p.1.zwnj &= x.zwnj; p.1.zwj &= x.zwj; } _ => o.push((n, x)) } }
            o.into_iter().map(|x| x.1).collect()
        };
        let has = |tag: &Tag| !looks(t.subst, gs, tag).is_empty();
        let stages = m.then.iter().enumerate().map(|(i, then)| Stage { looks: gather(t.subst, gs, Some(i)), then: *then }).collect();
        // only bits of features that the font has: some rules look whether it has one
        let simple = kind == Kind::Arabic && s == b"Arab" && ![b"init", b"medi", b"fina", b"isol"].into_iter().any(|t| has(t));
        let bits = bits.iter().filter(|b| has(&b.0)).copied().collect();
        let marks = !looks(t.place, gp, b"mark").is_empty();
        let old = kind == Kind::India && name.map_or(true, |n| n[3] != b'2');
        Plan { key: (*s, lang, back, user), t, kind, stages, place: gather(t.place, gp, None), bits, old, marks, simple, pairs: names(s).pop().unwrap() }
    }
    fn bit(&self, t: &Tag) -> u32 { self.bits.iter().find(|b| b.0 == *t).map_or(0, |b| b.1) }
    /// The lookups that a feature has, for questions about single glyphs
    fn of(&self, t: &Tag) -> Vec<Look> { let b = self.bit(t); if b == 0 { return vec![]; } self.stages.iter().flat_map(|s| s.looks.iter()).filter(|l| l.mask & b != 0).copied().collect() }
}

/// The text as letters of one script and one font. `c`: characters with their numbers; `back`: it runs from right to left; `near`: the letters before and behind it, which may join it (0: none).
/// The glyphs come as they are seen, from left to right.
pub fn shape(f: &Font, c: &[(u32, u32)], s: &Script, lang: u8, back: bool, user: &Option<Rc<Vec<(Tag, u32)>>>, near: (u32, u32)) -> Vec<Shaped> {
    if c.is_empty() { return vec![]; }
    let plan = {
        let mut p = f.plans.borrow_mut();
        match p.iter().find(|p| p.key.0 == *s && p.key.1 == lang && p.key.2 == back && p.key.3 == *user) { Some(x) => x.clone(), None => { let x = Rc::new(Plan::new(f, s, lang, back, user.clone())); if p.len() > 15 { p.remove(0); } p.push(x.clone()); x } }
    };
    let mut v: Vec<Glyph> = c.iter().map(|(c, cl)| glyph(*c, *cl)).collect();
    clusters(&mut v);
    // a script's features work in its own direction. Numbers have the other one.
    let turn = back != backwards(s) && !(backwards(s) && !back && !v.iter().any(|g| matches!(g.gc, 1..=5)) && v.iter().any(|g| g.gc == 9));
    let back_now = if turn { v = graphemes(v); !back } else { back };
    if back { for g in &mut v { let m = uchar::mirror(g.c); if m != g.c && f.glyph(m) != 0 { g.c = m; } else { g.mask |= plan.bit(b"rtlm"); } } }
    match plan.kind { Kind::Thai => sara(&mut v), Kind::Korean => korean(f, &plan, &mut v), Kind::India | Kind::All => vowels(f, s, &mut v), _ => {} }
    normal(f, &plan, &mut v);
    fractions(&plan, &mut v, back_now);
    match plan.kind {
        Kind::Arabic => arabic(&plan, &mut v, near),
        Kind::India | Kind::Khmer | Kind::Burmese => for g in &mut v { (g.cat, g.pos) = india(g.c); },
        Kind::All => { if joining(s) { arabic(&plan, &mut v, near); } for g in &mut v { g.cat = general(g); } }
        _ => {}
    }
    if plan.simple { presented(f, &mut v); }
    for g in &mut v { g.mask |= ALL; }
    let mut w = Work::new(f, plan.t, v, back_now);
    w.classify();
    if matches!(plan.kind, Kind::India | Kind::Khmer | Kind::Burmese | Kind::All) { syllables(&plan, &mut w.v); }
    for st in &plan.stages {
        for l in &st.looks { w.run(*l, false); }
        match st.then { Then::Nothing => {} Then::Clear => for g in &mut w.v { g.syl = 0; }, t => after(&plan, &mut w, t) }
    }
    // widths, and then positions
    w.p = w.v.iter().map(|g| { let a = (f.advance(g.g) * f.upem).round() as i32; Place { adv: a, base: a, ..Default::default() } }).collect();
    let early = matches!(plan.kind, Kind::Burmese | Kind::All);
    let late = matches!(plan.kind, Kind::Plain | Kind::Arabic | Kind::Hebrew | Kind::Thai);
    let shift = plan.place.is_empty() && !back_now;
    let flat = |w: &mut Work| for i in 0..w.v.len() { if w.v[i].is(MARK) { let q = &mut w.p[i]; if shift { q.x -= q.adv; } q.adv = 0; q.base = 0; } };
    if early { flat(&mut w); }
    for l in &plan.place { w.run(*l, true); }
    if plan.place.is_empty() && matches!(plan.kind, Kind::Plain | Kind::Arabic | Kind::Hebrew) { kern(f, &plan, &mut w); }
    if late { flat(&mut w); }
    for (g, q) in w.v.iter().zip(&mut w.p) { if g.unseen() { (q.adv, q.base, q.x, q.y) = (0, 0, 0, 0); } }
    w.settle();
    if !plan.marks && matches!(plan.kind, Kind::Plain | Kind::Arabic | Kind::Hebrew) { over(f, &mut w); }
    let mut o: Vec<Shaped> = w.v.iter().zip(&w.p).map(|(g, q)| Shaped { g: if g.unseen() { u16::MAX } else { g.g }, cl: g.cl, adv: q.adv, base: q.base, x: q.x, y: q.y }).collect();
    if back_now { o.reverse(); }
    o
}
fn glyph(c: u32, cl: u32) -> Glyph {
    let mut seen = 0;
    if uchar::is(c, uchar::IGNORABLE) && !matches!(c, 0x115f | 0x1160 | 0x3164 | 0xffa0 | 0x1bca0..=0x1bca3) {
        seen = UNSEEN;
        match c { 0x200c => seen |= ZWNJ, 0x200d => seen |= ZWJ, 0x34f | 0x180b..=0x180d | 0xe0020..=0xe007f => seen |= KEPT, _ => {} }
    }
    Glyph { c, cl, seen, gc: uchar::kind(c), cc: order(c), ..Default::default() }
}
fn mark(g: &Glyph) -> bool { matches!(g.gc, 6..=8) }
/// The order of marks as it is good for drawing: vowels of Hebrew and Arabic have another one in Unicode than fonts expect.
fn order(c: u32) -> u8 {
    match c { 0x1a60 | 0xfc6 => return 254, 0xf39 => return 127, _ => {} }
    match uchar::order(c) { 10 => 22, 11 => 15, 12 => 16, 13 => 17, 14 => 23, 15 => 18, 16 => 19, 17 => 20, 18 => 21, 19 => 14, 20 => 24, 21 => 12, 22 => 25, 23 => 13, 24 => 10, 25 => 11, 27 => 28, 28 => 29, 29 => 30, 30 => 31, 31 => 32, 32 => 33, 33 => 27, 84 => 4, 91 => 5, 103 => 3, 130 => 132, 132 => 131, o => o }
}
/// A letter and what sits on it are one cluster from the beginning.
fn clusters(v: &mut [Glyph]) {
    let mut i = 1;
    let mut flag = false;
    while i < v.len() {
        let c = v[i].c;
        let on = mark(&v[i]) || matches!(c, 0x1f3fb..=0x1f3ff | 0xff9e | 0xff9f | 0xe0020..=0xe007f | 0x200d);
        let both = !flag && matches!(c, 0x1f1e6..=0x1f1ff) && matches!(v[i - 1].c, 0x1f1e6..=0x1f1ff);
        flag = both;
        if on || both { v[i].cl = v[i - 1].cl; }
        if c == 0x200d && i + 1 < v.len() && matches!(v[i + 1].c, 0x1f000..=0x1faff | 0x2600..=0x27bf | 0x2b00..=0x2bff) { v[i + 1].cl = v[i].cl; i += 1; }
        i += 1;
    }
}
/// The other way round, but marks stay behind their letters.
fn graphemes(v: Vec<Glyph>) -> Vec<Glyph> { let mut o: Vec<Glyph> = Vec::with_capacity(v.len()); let mut e = v.len(); while e > 0 { let mut a = e - 1; while a > 0 && v[a - 1].cl == v[a].cl { a -= 1; } o.extend_from_slice(&v[a..e]); e = a; } o }
fn merge(v: &mut [Glyph], a: usize, b: usize) { if let Some(c) = v[a..b].iter().map(|g| g.cl).min() { let (from, to) = (v[a].cl, v[b - 1].cl); for g in v.iter_mut().skip(a.saturating_sub(8)).take(b - a + 16) { if g.cl == from || g.cl == to { g.cl = c; } } for g in &mut v[a..b] { g.cl = c; } } }

// ---- letters that are made of others ----
/// What a letter is made of, as far as the script wants to know that
fn split(p: &Plan, c: u32) -> Option<(u32, u32)> {
    match (p.kind, c) { (Kind::India, 0x931 | 0x9dc | 0x9dd | 0xb94) => None, (Kind::Khmer, 0x17be..=0x17c0 | 0x17c4 | 0x17c5) => Some((0x17c1, c)), _ => uchar::split(c) }
}
fn join(p: &Plan, a: u32, b: u32) -> Option<u32> {
    match p.kind {
        Kind::India | Kind::Khmer | Kind::All if matches!(uchar::kind(a), 6..=8) => None,
        Kind::India if (a, b) == (0x9af, 0x9bc) => Some(0x9df),
        // characters that old Hebrew fonts have instead of marks
        Kind::Hebrew if !p.marks => uchar::join(a, b).or_else(|| Some(match (a, b) {
            (0x5d9, 0x5b4) => 0xfb1d, (0x5f2, 0x5b7) => 0xfb1f, (0x5d0, 0x5b7) => 0xfb2e, (0x5d0, 0x5b8) => 0xfb2f, (0x5d5, 0x5b9) => 0xfb4b, (0xfb2a, 0x5bc) => 0xfb2c, (0xfb2b, 0x5bc) => 0xfb2d,
            (0x5d0..=0x5ea, 0x5bc) if !matches!(a, 0x5d7 | 0x5dd | 0x5df | 0x5e2 | 0x5e5) => a - 0x5d0 + 0xfb30, (0x5d1, 0x5bf) => 0xfb4c, (0x5db, 0x5bf) => 0xfb4d, (0x5e4, 0x5bf) => 0xfb4e, (0x5e9, 0x5c1) => 0xfb2a, (0xfb49, 0x5c1) => 0xfb2c, (0x5e9, 0x5c2) => 0xfb2b, (0xfb49, 0x5c2) => 0xfb2d, _ => return None })),
        _ => uchar::join(a, b),
    }
}
/// Characters become glyphs: a letter that the font does not have is taken apart, marks are brought into order, and what the font has as one becomes one.
fn normal(f: &Font, p: &Plan, v: &mut Vec<Glyph>) {
    let short = !matches!(p.kind, Kind::India | Kind::Khmer | Kind::Burmese | Kind::All);
    let mut o: Vec<Glyph> = Vec::with_capacity(v.len() + 4);
    let marks = v.iter().any(mark);
    fn apart(f: &Font, p: &Plan, short: bool, c: u32, o: &mut Vec<u32>) -> bool {
        let Some((a, b)) = split(p, c) else { return false };
        if b != 0 && f.glyph(b) == 0 { return false; }
        let has = f.glyph(a) != 0;
        if !(short && has) && a != c && apart(f, p, short, a, o) || has { if o.is_empty() { o.push(a); } } else { return false; }
        if b != 0 { o.push(b); }
        true
    }
    for (i, g) in v.iter().enumerate() {
        let own = f.glyph(g.c);
        // a letter with marks behind it is always taken apart, as they may belong between its own
        let quick = short && !(mark(g) || v.get(i + 1).is_some_and(mark));
        let mut parts = vec![];
        if !(quick && own != 0) && apart(f, p, quick, g.c, &mut parts) { o.extend(parts.into_iter().map(|c| Glyph { g: f.glyph(c), mask: g.mask, cat: g.cat, ..glyph(c, g.cl) })); continue; }
        let mut q = *g;
        q.g = own;
        if own == 0 { q.g = match g.c { 0x2011 => f.glyph(0x2010), 0xa0 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000 => { f.glyph(32) } _ => 0 }; }
        o.push(q);
    }
    if !marks { *v = o; return; }
    let mut i = 0;
    while i < o.len() {
        if o[i].cc == 0 { i += 1; continue; }
        let e = (i + 1..o.len()).find(|k| o[*k].cc == 0).unwrap_or(o.len());
        if e - i <= 32 {
            if !o[i..e].windows(2).all(|w| w[0].cc <= w[1].cc) { merge(&mut o, i, e); o[i..e].sort_by_key(|g| g.cc); }
            match p.kind { Kind::Arabic => arabic_marks(&mut o, i, e), Kind::Hebrew => for k in i + 2..e { if matches!(o[k - 2].cc, 20 | 21) && matches!(o[k - 1].cc, 22 | 23) && matches!(o[k].cc, 25 | 220) { merge(&mut o, k - 1, k + 1); o.swap(k - 1, k); break; } }, _ => {} }
        }
        i = e;
    }
    // a joiner of marks that has kept nothing from its place is not in the way
    for i in 1..o.len().max(1) - 1 { if o[i].c == 0x34f && (o[i + 1].cc == 0 || o[i - 1].cc <= o[i + 1].cc) { o[i].seen &= !KEPT; } }
    let mut n: Vec<Glyph> = Vec::with_capacity(o.len());
    let mut start = 0;
    for g in o {
        if !n.is_empty() && mark(&g) && (start == n.len() - 1 || n[n.len() - 1].cc < g.cc) {
            if let Some(c) = join(p, n[start].c, g.c).filter(|c| f.glyph(*c) != 0) {
                n.push(g);
                let l = n.len();
                merge(&mut n, start, l);
                n.pop();
                let s = n[start];
                n[start] = Glyph { g: f.glyph(c), mask: s.mask, cat: s.cat, ..glyph(c, s.cl) };
                continue;
            }
        }
        n.push(g);
        if g.cc == 0 { start = n.len() - 1; }
    }
    *v = n;
}
/// Numbers on both sides of a stroke for fractions
fn fractions(p: &Plan, v: &mut [Glyph], back: bool) {
    let (f, n, d) = (p.bit(b"frac"), p.bit(b"numr"), p.bit(b"dnom"));
    if f == 0 && (n == 0 || d == 0) { return; }
    let (before, behind) = if back { (d, n) } else { (n, d) };
    for i in 0..v.len() {
        if v[i].c != 0x2044 { continue; }
        let a = (0..i).rev().take_while(|k| v[*k].gc == 9).last().unwrap_or(i);
        let e = (i + 1..v.len()).find(|k| v[*k].gc != 9).unwrap_or(v.len());
        if a == i || e == i + 1 { continue; }
        for (k, g) in v.iter_mut().enumerate().take(e).skip(a) { g.mask |= f | if k < i { before } else if k > i { behind } else { 0 }; }
    }
}
/// Distances of an old font
fn kern(f: &Font, p: &Plan, w: &mut Work) {
    if f.kern == 0 || p.stages.is_empty() { return; }
    let all: Vec<usize> = (0..w.v.len()).filter(|i| !w.v[*i].is(MARK) && !w.v[*i].unseen()).collect();
    for x in all.windows(2) { let (a, b) = if w.back { (x[1], x[0]) } else { (x[0], x[1]) }; let k = (f.pair(&p.pairs, w.v[a].g, w.v[b].g) * f.upem).round() as i32; let (h, r) = (k >> 1, k - (k >> 1)); w.p[x[0]].adv += h; w.p[x[1]].adv += r; w.p[x[1]].x += r; }
}
/// A font that does not say where marks belong: over the middle of the letter
fn over(f: &Font, w: &mut Work) {
    let mut base = None;
    for i in 0..w.v.len() {
        if w.v[i].gc != 6 { base = Some(i); continue; }
        let Some(b) = base else { continue };
        if w.v[i].unseen() || w.v[b].unseen() { continue; }
        let (m, l) = (f.outline(w.v[i].g).bounds(), f.outline(w.v[b].g).bounds());
        let between: i32 = if w.back { -w.p[b + 1..=i].iter().map(|q| q.adv).sum::<i32>() } else { w.p[b..i].iter().map(|q| q.adv).sum() };
        w.p[i].x = (((l.l + l.r) / 2. - (m.l + m.r) / 2.) * f.upem) as i32 - between;
        w.p[i].adv = 0; w.p[i].base = 0;
    }
}

// ---- Arabic ----
/// Scripts beside Arabic whose letters change with their neighbours
fn joining(s: &Script) -> bool { matches!(s, b"Mong" | b"Nkoo" | b"Syrc" | b"Mand" | b"Phag" | b"Mani" | b"Phlp" | b"Adlm" | b"Rohg" | b"Sogd" | b"Chrs" | b"Ougr") }
fn arabic(p: &Plan, v: &mut [Glyph], near: (u32, u32)) {
    let form = |t: &Tag| p.bit(t);
    // letters of Syriac: alaph, and those of the kind of dalath
    let sort = |c: u32| match c { 0x710 => 4, 0x715 | 0x716 | 0x72a | 0x72f => 5, _ => match uchar::joins(c) { 0 => 0, 1 => 2, 3 => 7, _ => 3 } };
    const N: u8 = 7;
    // for each state and each kind of letter: the form of the one before, its own, and what comes next. 0 alone, 1 end, 2 and 3 other ends, 4 middle, 5 another middle, 6 beginning
    const T: [[(u8, u8, u8); 6]; 7] = [
        [(N, N, 0), (N, 0, 2), (N, 0, 1), (N, 0, 2), (N, 0, 1), (N, 0, 6)], [(N, N, 0), (N, 0, 2), (N, 0, 1), (N, 0, 2), (N, 2, 5), (N, 0, 6)],
        [(N, N, 0), (N, 0, 2), (6, 1, 1), (6, 1, 3), (6, 1, 4), (6, 1, 6)], [(N, N, 0), (N, 0, 2), (4, 1, 1), (4, 1, 3), (4, 1, 4), (4, 1, 6)],
        [(N, N, 0), (N, 0, 2), (5, 0, 1), (5, 0, 2), (5, 2, 5), (5, 0, 6)], [(N, N, 0), (N, 0, 2), (0, 0, 1), (0, 0, 2), (0, 2, 5), (0, 0, 6)], [(N, N, 0), (N, 0, 2), (N, 0, 1), (N, 0, 2), (N, 3, 5), (N, 0, 6)]];
    let (mut state, mut last) = (if near.0 != 0 { T[0][sort(near.0) % 7].2 } else { 0 }, None);
    for i in 0..v.len() {
        let k = sort(v[i].c);
        v[i].pos = N;
        if k == 7 { continue; }
        let (a, b, n) = T[state as usize][k];
        if let (Some(l), true) = (last, a != N) { let g: &mut Glyph = &mut v[l]; g.pos = a; }
        v[i].pos = b;
        last = Some(i);
        state = n;
    }
    if let (Some(l), true) = (last, near.1 != 0) { let a = T[state as usize][sort(near.1) % 7].0; if a != N { v[l].pos = a; } }
    for i in 1..v.len() { if matches!(v[i].c, 0x180b..=0x180d) { v[i].pos = v[i - 1].pos; } }
    let bits = [b"isol", b"fina", b"fin2", b"fin3", b"medi", b"med2", b"init"].map(form);
    for g in v { if g.pos < N { g.mask |= bits[g.pos as usize]; } }
}
/// Fonts without features for it have characters for the forms.
fn presented(f: &Font, v: &mut Vec<Glyph>) {
    let mut i = 0;
    while i < v.len() {
        let form = match v[i].pos { 1..=3 => 1, 4 | 5 => 3, 6 => 2, _ => 0 };
        if let Some(q) = script::shape(v[i].c, form).map(|c| f.glyph(c)).filter(|g| *g != 0) { v[i].g = q; }
        if v[i].c == 0x644 {
            if let Some(j) = (i + 1..v.len()).find(|j| !mark(&v[*j])) {
                if let Some(q) = script::lam(v[j].c, form).map(|c| f.glyph(c)).filter(|g| *g != 0) { v[i].g = q; merge(v, i, j + 1); v.remove(j); }
            }
        }
        i += 1;
    }
}
/// Some marks come first: https://www.unicode.org/reports/tr53/
fn arabic_marks(v: &mut [Glyph], mut start: usize, end: usize) {
    let first = |c: u32| matches!(c, 0x654 | 0x655 | 0x658 | 0x6dc | 0x6e3 | 0x6e7 | 0x6e8 | 0x8ca | 0x8cb | 0x8cd..=0x8cf | 0x8d3 | 0x8f3);
    let mut i = start;
    for cc in [220, 230] {
        while i < end && v[i].cc < cc { i += 1; }
        if i == end { break; }
        if v[i].cc > cc { continue; }
        let mut j = i;
        while j < end && v[j].cc == cc && first(v[j].c) { j += 1; }
        if i == j { continue; }
        merge(v, start, j);
        v[start..j].rotate_right(j - i);
        for g in &mut v[start..start + j - i] { g.cc = if cc == 220 { 25 } else { 26 }; }
        start += j - i;
        i = j;
    }
}

// ---- Thai, Lao and Korean ----
/// The vowel am is a circle over the letter, below its tone, and a sign behind it.
fn sara(v: &mut Vec<Glyph>) {
    let mut i = 0;
    while i < v.len() {
        let c = v[i].c;
        if c & !0x80 != 0xe33 { i += 1; continue; }
        let cl = v[i].cl;
        v[i] = Glyph { mask: v[i].mask, ..glyph(c - 1, cl) };
        let mut circle = glyph(c - 0xe33 + 0xe4d, cl);
        circle.gc = 6;
        let mut a = i;
        while a > 0 && matches!(v[a - 1].c & !0x80, 0xe34..=0xe37 | 0xe47..=0xe4e | 0xe31 | 0xe3b) { a -= 1; }
        v.insert(a, circle);
        let from = if a < i { a } else { a.saturating_sub(1) };
        merge(v, from, i + 2);
        i += 2;
    }
}
/// Parts of a syllable become the character for it if the font has that, and otherwise get the features for parts.
fn korean(f: &Font, p: &Plan, v: &mut Vec<Glyph>) {
    let (l, w, t) = (|c: u32| matches!(c, 0x1100..=0x115f | 0xa960..=0xa97c), |c: u32| matches!(c, 0x1160..=0x11a7 | 0xd7b0..=0xd7c6), |c: u32| matches!(c, 0x11a8..=0x11ff | 0xd7cb..=0xd7fb));
    let bits = [p.bit(b"ljmo"), p.bit(b"vjmo"), p.bit(b"tjmo")];
    let has = |c: u32| f.glyph(c) != 0;
    let mut o: Vec<Glyph> = Vec::with_capacity(v.len());
    let (mut i, mut syl) = (0, (0, 0));
    while i < v.len() {
        let g = v[i];
        let next = v.get(i + 1).map_or(0, |g| g.c);
        if matches!(g.c, 0x302e | 0x302f) {
            // a mark for the tone stands before the syllable
            o.push(g);
            if syl.0 < syl.1 && syl.1 == o.len() - 1 && f.advance(f.glyph(g.c)) != 0. { let e = o.len(); merge(&mut o, syl.0, e); o[syl.0..].rotate_right(1); }
            i += 1;
            syl = (o.len(), o.len());
            continue;
        }
        let from = o.len();
        let mut parts: Vec<u32> = vec![];
        let mut used = 1;
        if l(g.c) && w(next) {
            let last = v.get(i + 2).map_or(0, |g| g.c);
            used = if t(last) { 3 } else { 2 };
            let one = uchar::join(g.c, next).and_then(|s| if used == 3 { uchar::join(s, last) } else { Some(s) });
            parts = match one.filter(|c| has(*c)) { Some(c) => vec![c], None => v[i..i + used].iter().map(|g| g.c).collect() };
        } else if (0xac00..0xd7a4).contains(&g.c) {
            let k = g.c - 0xac00;
            let open = k % 28 == 0;
            if let Some(c) = uchar::join(g.c, next).filter(|c| open && has(*c)) { parts = vec![c]; used = 2; }
            else if !has(g.c) || open && t(next) {
                let mut q = vec![0x1100 + k / 588, 0x1161 + k % 588 / 28];
                if !open { q.push(0x11a7 + k % 28); }
                if q.iter().all(|c| has(*c)) { if has(g.c) && open { q.push(next); used = 2; } parts = q; }
            }
            if parts.is_empty() && has(g.c) { parts = vec![g.c]; }
        }
        if parts.is_empty() { o.push(g); i += 1; continue; }
        let cl = v[i..i + used].iter().map(|g| g.cl).min().unwrap();
        let n = parts.len();
        for (k, c) in parts.into_iter().enumerate() { let mut q = glyph(c, cl); q.mask = g.mask | if n > 1 { bits[k] } else { 0 }; o.push(q); }
        i += used;
        syl = (from, o.len());
    }
    *v = o;
}

// ---- syllables ----
// parts of a syllable in the scripts of India, in Khmer and in Burmese
const X: u8 = 0; const C: u8 = 1; const V: u8 = 2; const N: u8 = 3; const H: u8 = 4; const NJ: u8 = 5; const J: u8 = 6; const M: u8 = 7; const SM: u8 = 8; const A: u8 = 9; const PH: u8 = 10; const DOT: u8 = 11; const RS: u8 = 12; const MP: u8 = 13; const REPHA: u8 = 14; const RA: u8 = 15; const CM: u8 = 16; const SY: u8 = 17; const CS: u8 = 18;
const V_ABOVE: u8 = 20; const V_BELOW: u8 = 21; const V_PRE: u8 = 22; const V_POST: u8 = 23; const ROBATIC: u8 = 25; const XG: u8 = 26; const YG: u8 = 27; const AS: u8 = 32; const MH: u8 = 35; const MR: u8 = 36; const MW: u8 = 37; const MY: u8 = 38; const PT: u8 = 39; const VS: u8 = 40; const ML: u8 = 41;
// and where they go
const TO_REPH: u8 = 1; const PRE_M: u8 = 2; const PRE_C: u8 = 3; const BASE_C: u8 = 4; const AFTER_MAIN: u8 = 5; const ABOVE_C: u8 = 6; const BEFORE_SUB: u8 = 7; const BELOW_C: u8 = 8; const AFTER_SUB: u8 = 9; const POST_C: u8 = 11; const AFTER_POST: u8 = 12; const SMVD: u8 = 13; const END: u8 = 14;
/// The part that a sign has in its syllable, and its place
fn india(c: u32) -> (u8, u8) {
    if !matches!(c, 0x900..=0xd7f | 0x1000..=0x109f | 0x1780..=0x17ff | 0x19e0..=0x19ff | 0x1cd0..=0x1cff | 0x2000..=0x209f | 0xa8e0..=0xa8ff | 0xa9e0..=0xa9ff | 0xaa60..=0xaa7f | 0xfe00..=0xfe0f | 0x25cc | 0xa0 | 0xb2 | 0xb3 | 0xd7 | 0x25fb..=0x25fe | 0x30..=0x39 | 0x2d | 0x11301..=0x11303 | 0x1133b | 0x1133c) { return (X, END); }
    let cat = match c {
        0xfe00..=0xfe0f => VS, 0x2015 | 0x2022 | 0x25fb..=0x25fe | 0x9fc | 0xc80 | 0xd04 | 0x17d9 | 0x104a => PH,
        0x930 | 0x9b0 | 0x9f0 | 0xa30 | 0xab0 | 0xb30 | 0xbb0 | 0xc30 | 0xcb0 | 0xd30 | 0x179a | 0x1004 | 0x101b | 0x105a => RA,
        0x953 | 0x954 | 0x11301..=0x11303 | 0x1038 | 0x1087..=0x108d | 0x108f | 0x109a..=0x109c => SM, 0xa40 => MP, 0xa72 | 0xa73 | 0x1cf5 | 0x1cf6 | 0x104e => C, 0x1ce2..=0x1ce8 | 0x1ced | 0x1032 | 0x1036 => A,
        0xa8f2..=0xa8f7 | 0x1ce9..=0x1cec | 0x1cee..=0x1cf1 => SY, 0xa51 => M, 0x1133b | 0x1133c | 0xafb | 0xb55 => N, 0x25cc => DOT,
        0x17cc | 0x17c9 | 0x17ca => ROBATIC, 0x17c6 | 0x17cb | 0x17cd..=0x17d1 => XG, 0x17c7 | 0x17c8 | 0x17dd | 0x17d3 => YG,
        0x103a => AS, 0x103e => MH, 0x1060 => ML, 0x103c => MR, 0x103d | 0x1082 => MW, 0x103b | 0x105e | 0x105f => MY, 0x1063 | 0x1064 | 0x1069..=0x106d | 0xaa7b => PT,
        // by ICU's numbers for the parts
        _ => match uchar::role(c) { 1 => SY, 2 | 18 | 28 | 32 => SM, 3 | 12 | 24 | 25 => PH, 4 => A, 5 | 6 | 8 | 9 => C, 7 | 11 | 15 | 16 => CM, 10 | 26 | 34 => M, 13 => REPHA, 17 => CS, 19 | 31 => H, 20 => J, 22 => NJ, 23 | 30 => N, 27 => RS, 33 | 35 => V, _ => X },
    };
    if matches!(cat, C | CS | RA | CM | V | PH | DOT) { return (cat, BASE_C); }
    // left, above, below, right; signs with several parts count as the last one
    let side = match uchar::place(c) { 4 => 0, 8 | 11 => 1, 1 | 9 | 15 => 2, 3 | 5 | 7 | 10 | 12 | 13 => 3, 6 => 4, 14 => 5, _ => 9 };
    match c { 0xb01 => return (cat, BEFORE_SUB), 0xa51 => return (cat, BELOW_C), _ => {} }
    if matches!(cat, M | MP) {
        if matches!(c, 0x1000..=0x109f | 0x1780..=0x17ff | 0xa9e0..=0xa9ff | 0xaa60..=0xaa7f) { return ([V_PRE, V_ABOVE, V_BELOW, V_POST].get(side).copied().unwrap_or(cat), END); }
        let late = if c <= 0xc7f { c <= 0xc42 } else { c < 0xcc3 || c > 0xcd6 };
        let block = (c - 0x900) >> 7;
        // for each script by its block
        return (cat, match (side, block) {
            (0 | 5, _) => PRE_M, (3, 0) => AFTER_SUB, (3, 1..=5 | 8) => AFTER_POST, (3, 6 | 7) => if late { BEFORE_SUB } else { AFTER_SUB },
            (1, 2) => AFTER_POST, (1, 4) => AFTER_MAIN, (1, 6 | 7) => BEFORE_SUB, (1, _) => AFTER_SUB, (2, 0 | 1 | 4) => AFTER_SUB, (2, 2 | 3 | 5 | 8) => AFTER_POST, (2, 6 | 7) => BEFORE_SUB, (4, _) => AFTER_MAIN, _ => AFTER_SUB });
    }
    if matches!(cat, SM | A | SY) { return (cat, SMVD); }
    if matches!(cat, RS | H) { return (cat, [PRE_C, ABOVE_C, BELOW_C, POST_C, AFTER_MAIN, PRE_M].get(side).copied().unwrap_or(END)); }
    (cat, END)
}
// parts of a syllable by the rules for all other scripts
const UB: u8 = 1; const UN: u8 = 4; const UGB: u8 = 5; const UCGJ: u8 = 6; const USUB: u8 = 11; const UH: u8 = 12; const UHN: u8 = 13; const UZ: u8 = 14; const UWJ: u8 = 16; const UR: u8 = 18; const UPRE: u8 = 22; const UVMPRE: u8 = 23; const UCS: u8 = 43; const UIS: u8 = 44; const USK: u8 = 48; const UHVM: u8 = 53;
fn general(g: &Glyph) -> u8 {
    let c = g.c;
    // Unicode says nothing of some signs, and of others something that is no good for this: what Microsoft has written down instead
    let r = match c {
        0x1ce2..=0x1ce8 | 0x1cf8 | 0x1cf9 => 4, 0xf18 | 0xf19 | 0xf3e | 0xf3f | 0xb55 | 0x10eab | 0x10eac | 0x16f51..=0x16f87 => 34, 0x193a | 0xaa29 | 0x10a0d => 2, 0xf7f => 6, 0x11a3a => 17, 0x11a3b..=0x11a3e => 15, 0x1c36 => 28, 0x11134 | 0x10d27 => 18, 0x2d7f => 31, 0x1880..=0x1884 => 12,
        0x1ced | 0x1a7b | 0x1a7c | 0x1a7f | 0x7eb..=0x7f3 | 0x7fd | 0xf86 | 0xf87 | 0x10d24..=0x10d26 | 0x10f46..=0x10f50 | 0x16b30..=0x16b36 | 0x16f8f..=0x16f92 | 0x1e130..=0x1e136 | 0x1e2ec..=0x1e2ef => 30,
        0xf71 | 0xf39 | 0x859..=0x85b | 0x1885 | 0x1886 | 0x18a9 | 0x10ae5 | 0x10ae6 | 0x16f4f | 0x1bc9d | 0x1bc9e | 0x1e944..=0x1e94a => 23, 0x25cc | 0xaab1 | 0xaaba | 0xaabd | 0xf04..=0xf06 | 0x1800 | 0x1807 | 0x180a | 0x16fe4 | 0x1e14f => 5,
        _ => match (uchar::role(c), g.gc) { (0, 1..=5) if c > 0x7bf => 5, (0, 9) if c > 0x7bf => 24, (r, _) => r },
    };
    let at = match c {
        0xf72 | 0xf7a..=0xf7d | 0xf80 | 0xa9bf | 0x10a38 | 0x11127..=0x11129 | 0x1112d | 0x11130 | 0x1bf2 | 0x1bf3 | 0x859..=0x85b | 0x18a9 | 0x10ae5 | 0x10ae6 | 0x10f46..=0x10f50 | 0x16f4f | 0x16f51..=0x16f87 | 0x16f8f..=0x16f92 => 1, 0x1c29 => 4, 0xa9be | 0x10a0c | 0x11942 => 7,
        0x11302 | 0x11303 | 0x114c1 | 0xf74 | 0x1a18 | 0xaa35 | 0x1112a | 0x1112b | 0x11131 | 0x11132 | 0x7eb..=0x7f3 | 0x7fd | 0x1885 | 0x1886 | 0x1cf8 | 0x1cf9 | 0x10d24..=0x10d27 | 0x10eab | 0x10eac | 0x16b30..=0x16b36 | 0x1e130..=0x1e136 | 0x1e2ec..=0x1e2ef | 0x1e944..=0x1e94a => 8, _ => uchar::place(c),
    };
    let letter = g.gc == 5;
    let gone = uchar::is(c, uchar::IGNORABLE);
    // above, below, behind, before
    let side = |a: u8, b: u8, p: u8, f: u8, high: &[u8], low: &[u8], left: &[u8]| if high.contains(&at) { a } else if low.contains(&at) { b } else if left.contains(&at) { f } else { p };
    match r {
        5 | 8 | 24 | 29 | 35 => return UB, 25 => return UHN, 20 => return UCGJ, 22 => return UZ, 12 => return UGB, 3 => return UN, 17 => return UCS, 19 if c != 0x1a60 => return UIS, _ => {}
    }
    if letter && matches!(r, 1 | 2 | 7 | 11 | 15 | 33 | 34) { return UB; }
    if c == 0x1a60 { return USK; }
    if c == 0xdca { return UHVM; }
    match r {
        31 => UH, 13 | 14 => UR,
        7 | 16 => side(24, 25, 26, 26, &[8], &[1], &[]),
        28 => side(45, 46, 47, 47, &[8], &[1], &[]),
        9 | 11 => side(27, 28, 29, 30, &[8], &[1, 2, 3], &[4, 15]),
        10 | 18 | 23 => side(31, 32, 32, 32, &[8], &[1, 6], &[]),
        15 => USUB,
        26 | 33 | 34 => side(33, 34, 35, UPRE, &[8, 9, 10, 13], &[1, 6, 3], &[4, 11, 12, 5]),
        2 | 4 | 27 | 30 | 32 => side(37, 38, 39, UVMPRE, &[8], &[1, 6], &[4]),
        _ => {
            if gone && matches!(g.gc, 6..=8) { return UCGJ; }
            if uchar::joins(c) == 1 || uchar::joins(c) == 2 && r != 20 { return UB; }
            if matches!(c, 0x2015 | 0x2022 | 0x25fb..=0x25fe) { return UGB; }
            // (signs that dance over notes)
            if matches!(c, 0x1b6b | 0x1b6d..=0x1b73) { return 41; }
            if c == 0x1b6c { return 42; }
            if gone && !matches!(c, 0x115f | 0x1160 | 0x3164 | 0xffa0 | 0x1bca0..=0x1bca3) || g.gc == 0 { return UWJ; }
            0
        }
    }
}
/// How syllables look in each of the scripts, and which kind they are. The last bits of `syl` are the number of the pattern.
fn syllables(p: &Plan, v: &mut [Glyph]) {
    thread_local! { static MACHINES: RefCell<[Option<Machine>; 4]> = const { RefCell::new([None, None, None, None]) }; }
    let k = match p.kind { Kind::India => 0, Kind::Khmer => 1, Kind::Burmese => 2, _ => 3 };
    MACHINES.with(|m| {
        let mut m = m.borrow_mut();
        let m = m[k].get_or_insert_with(|| match k {
            0 => {
                // in the letters of the table below: c and r letters, h the sign that takes the vowel away, m vowels, n the dot below
                let names = [('c', C), ('r', RA), ('v', V), ('n', N), ('h', H), ('z', NJ), ('j', J), ('m', M), ('s', SM), ('a', A), ('p', PH), ('d', DOT), ('x', RS), ('q', MP), ('R', REPHA), ('u', CM), ('y', SY), ('k', CS)];
                let (n, cn) = ("((z?x)?(nn?)?)", "((c|r)j?((z?x)?(nn?)?)?)");
                let tail = "(((j|z)?ss?z?)?a*)";
                let half = "((j|z)?h(jn?)?)";
                let more = format!("(({half}{cn})*u?({half}|hz|((j|z)*(m|s?q)n?h?)*){tail})");
                let reph = "((rh)|R)";
                Machine::new(&names, &[&format!("(R|k)?{cn}{more}"), &format!("{reph}?v{n}?(j|{more})"), &format!("((R|k)?p|{reph}?d){n}?{more}"), &format!("yn?{tail}"), &format!("{reph}?{n}?{more}"), "."])
            }
            1 => {
                let names = [('c', C), ('r', RA), ('v', V), ('h', H), ('z', NJ), ('j', J), ('p', PH), ('d', DOT), ('a', V_ABOVE), ('b', V_BELOW), ('e', V_PRE), ('o', V_POST), ('t', ROBATIC), ('x', XG), ('y', YG), ('~', 255)];
                let cn = "((c|r|v)((j|z)?t)?)";
                let x = "((j|z)*x)*";
                let broken = format!("(t?(h{cn})*(h|{x}e?{x}b?{x}((j|z)?a)?{x}o?{x}(h(c|r|v))?y*))");
                Machine::new(&names, &[&format!("({cn}|p|d){broken}"), "~", "~", "~", &broken, "."])
            }
            2 => {
                let names = [('c', C), ('r', RA), ('i', V), ('n', N), ('h', H), ('z', NJ), ('j', J), ('s', SM), ('g', PH), ('d', DOT), ('a', A), ('k', CS), ('A', V_ABOVE), ('B', V_BELOW), ('E', V_PRE), ('O', V_POST), ('t', AS), ('H', MH), ('R', MR), ('W', MW), ('Y', MY), ('P', PT), ('v', VS), ('L', ML), ('~', 255)];
                let medial = "(Y?t?R?((WH?L?|HL?|L)t?)?)";
                let vowel = "((Ev?)*A*B*a*(nt?)?)";
                let post = "(OH?L?t*A*a*(nt?)?)";
                let tail = format!("((h(c|r|i)v?)*(h|t*{medial}{vowel}{post}*(Pa*n?t?)*s*(j|z)?))");
                Machine::new(&names, &[&format!("(rth|k)?(c|r|i|g|d)v?{tail}"), "~", "~", "~", &format!("(rth)?v?{tail}"), "."])
            }
            _ => {
                let names = [('B', UB), ('N', UN), ('G', UGB), ('S', USUB), ('H', UH), ('K', UHN), ('z', UZ), ('R', UR), ('C', UCS), ('I', UIS), ('k', USK), ('M', UHVM), ('O', 0), ('a', 24), ('b', 25), ('c', 26), ('d', 27), ('e', 28), ('f', 29), ('g', 30), ('h', 31), ('i', 32), ('j', 33), ('l', 34), ('m', 35), ('n', UPRE), ('o', 37), ('p', 38), ('q', 39), ('r', UVMPRE), ('s', 41), ('t', 42), ('u', 45), ('v', 46), ('w', 47)];
                let mods = "(h*i*(((H|M|I|k)B|S)h*i*)*)";
                let middle = format!("({mods}g?d?e?f?(n*j*l*m*|H)(M?r*o*p*q*)(kB)*)");
                let tail = format!("({middle}a*b*c*(u*v*|w?))");
                let start = "((R|C)?(B|G))";
                let any = format!("({tail}|{middle}k|(s+t*|t+)|{mods}I)");
                Machine::new(&names, &[&format!("{start}{mods}Iz?"), &format!("{start}{middle}kz?"), &format!("{start}{tail}z?"), &format!("N(KN)*Kz?"), &format!("R?({any}|(KN)*K|(KN)+)z?"), &format!("N(KN)*z?"), &format!("(O|G){any}?z?"), "."])
            }
        });
        // what nobody sees is not a part of a syllable in the rules for all
        let on: Vec<usize> = (0..v.len()).filter(|i| k != 3 || v[*i].cat != UCGJ && !(v[*i].cat == UZ && (i + 1..v.len()).find(|j| v[*j].cat != UCGJ).is_some_and(|j| mark(&v[j])))).collect();
        let (mut at, mut number) = (0, 1u8);
        let mut from = 0;
        while at < on.len() {
            let (n, kind) = m.first(on[at..].iter().map(|i| v[*i].cat));
            let n = n.max(1);
            let to = on.get(at + n).copied().unwrap_or(v.len());
            for g in &mut v[from..to] { g.syl = number << 4 | kind; }
            from = to;
            at += n;
            number = number % 15 + 1;
        }
        if on.is_empty() { for g in v.iter_mut() { g.syl = 0x1f; } }
    });
    if p.kind == Kind::All { first_marks(p, v); }
}
/// The pattern of a syllable without a letter
const BROKEN: u8 = 4;
fn parts(v: &[Glyph]) -> Vec<(usize, usize)> { let mut o = vec![]; let mut a = 0; while a < v.len() { let e = (a + 1..v.len()).find(|k| v[*k].syl != v[a].syl).unwrap_or(v.len()); o.push((a, e)); a = e; } o }
/// A sign without a letter stands on a circle of dots.
fn circles(w: &mut Work, cat: u8, repha: Option<u8>) {
    if !w.v.iter().any(|g| g.syl & 15 == BROKEN) { return; }
    let g = w.f.glyph(0x25cc);
    if g == 0 { return; }
    for (a, e) in parts(&w.v).into_iter().rev() {
        if w.v[a].syl & 15 != BROKEN { continue; }
        let at = (a..e).find(|k| Some(w.v[*k].cat) != repha).unwrap_or(e);
        let o = w.v[a];
        w.v.insert(at, Glyph { g, mask: o.mask, syl: o.syl, cat, pos: END, kind: 0, ..glyph(0x25cc, o.cl) });
    }
}
fn after(p: &Plan, w: &mut Work, t: Then) {
    match t {
        Then::India1 => india_first(p, w),
        Then::India2 => for (a, e) in parts(&w.v) { india_last(p, w, a, e); },
        Then::Khmer => { circles(w, DOT, None); for (a, e) in parts(&w.v) { if w.v[a].syl & 15 != 5 { khmer(p, w, a, e); } } }
        Then::Burmese => { circles(w, DOT, None); for (a, e) in parts(&w.v) { if w.v[a].syl & 15 != 5 { burmese(w, a, e); } } }
        Then::Reph => { let m = p.bit(b"rphf"); if m != 0 { for (a, e) in parts(&w.v) { if let Some(i) = (a..e).take_while(|i| w.v[*i].mask & m != 0).find(|i| w.v[*i].is(CHANGED)) { w.v[i].cat = UR; } } } for g in &mut w.v { g.kind &= !CHANGED; } }
        Then::Pref => for (a, e) in parts(&w.v) { if let Some(i) = (a..e).find(|i| w.v[*i].is(CHANGED)) { w.v[i].cat = UPRE; } },
        Then::All => { circles(w, UB, Some(UR)); for (a, e) in parts(&w.v) { if matches!(w.v[a].syl & 15, 0 | 1 | 2 | 4 | 6) { all(w, a, e); } } for g in &mut w.v { g.syl = 0; } }
        _ => {}
    }
}
/// The rules for all scripts: features for the beginning of a word and its end, and for the letter that floats above the next one
fn first_marks(p: &Plan, v: &mut [Glyph]) {
    let reph = p.bit(b"rphf");
    let s = parts(v);
    if reph != 0 { for (a, e) in &s { let n = if v[*a].cat == UR { 1 } else { 3.min(e - a) }; for g in &mut v[*a..a + n] { g.mask |= reph; } } }
    if joining(&p.key.0) { return; }
    let m = [b"isol", b"init", b"medi", b"fina"].map(|t| p.bit(t));
    let all = m[0] | m[1] | m[2] | m[3];
    if all == 0 { return; }
    let mut last: Option<(usize, usize, usize)> = None;
    for (a, e) in s {
        if v[a].syl & 15 == 7 { last = None; continue; }
        let joined = matches!(last, Some((.., 0 | 3)));
        if joined { let (b, f, k) = last.unwrap(); let k = if k == 3 { 2 } else { 1 }; for g in &mut v[b..f] { g.mask = g.mask & !all | m[k]; } }
        let k = if joined { 3 } else { 0 };
        for g in &mut v[a..e] { g.mask = g.mask & !all | m[k]; }
        last = Some((a, e, k));
    }
}
fn all(w: &mut Work, a: usize, e: usize) {
    let halant = |g: &Glyph| matches!(g.cat, UH | UHVM | UIS) && !g.is(JOINED);
    if w.v[a].cat == UR && e - a > 1 {
        for mut i in a + 1..e {
            let post = matches!(w.v[i].cat, 22..=30 | 33..=35 | 37..=39 | 45..=47) || halant(&w.v[i]);
            if post || i == e - 1 { if post { i -= 1; } w.merge(a, i + 1); w.v[a..=i].rotate_left(1); break; }
        }
    }
    let mut j = a;
    for i in a..e {
        if halant(&w.v[i]) { j = i + 1; } else if matches!(w.v[i].cat, UPRE | UVMPRE) && w.v[i].part() == 0 && j < i { w.merge(j, i + 1); w.v[j..=i].rotate_right(1); }
    }
}
fn khmer(p: &Plan, w: &mut Work, a: usize, e: usize) {
    let m = p.bit(b"blwf") | p.bit(b"abvf") | p.bit(b"pstf");
    for g in &mut w.v[a + 1..e] { g.mask |= m; }
    let mut n = 0;
    for i in a + 1..e {
        if w.v[i].cat == H && n <= 2 && i + 1 < e {
            n += 1;
            if w.v[i + 1].cat != RA { continue; }
            for g in &mut w.v[i..i + 2] { g.mask |= p.bit(b"pref"); }
            w.merge(a, i + 2);
            w.v[a..i + 2].rotate_right(2);
            for g in &mut w.v[i + 2..e] { g.mask |= p.bit(b"cfar"); }
            n = 2;
        } else if w.v[i].cat == V_PRE { w.merge(a, i + 1); w.v[a..=i].rotate_right(1); }
    }
}
/// In the order of their places; whatever a sign passes on its way becomes one cluster with it.
fn sorted(w: &mut Work, a: usize, e: usize) {
    for i in a + 1..e { let mut j = i; while j > a && w.v[j - 1].pos > w.v[i].pos { j -= 1; } if j < i { w.merge(j, i + 1); w.v[j..=i].rotate_right(1); } }
}
fn burmese(w: &mut Work, a: usize, e: usize) {
    let kinzi = a + 3 <= e && w.v[a].cat == RA && w.v[a + 1].cat == AS && w.v[a + 2].cat == H;
    let from = if kinzi { a + 3 } else { a };
    let base = (from..e).find(|i| matches!(w.v[*i].cat, C | CS | RA | V | PH | DOT) && !w.v[*i].is(JOINED)).unwrap_or(if kinzi { a } else { from });
    let mut pos = AFTER_MAIN;
    for i in a..e {
        let c = w.v[i].cat;
        w.v[i].pos = if i < from { AFTER_MAIN } else if i < base { PRE_C } else if i == base { BASE_C } else {
            match c { MR => PRE_C, V_PRE => PRE_M, VS => w.v[i - 1].pos, V_BELOW if pos == AFTER_MAIN => { pos = BELOW_C; pos } A if pos == BELOW_C => BEFORE_SUB, V_BELOW if pos == BELOW_C => pos, _ => { if pos == BELOW_C { pos = AFTER_SUB; } pos } }
        };
    }
    sorted(w, a, e);
    let left: Vec<usize> = (a..e).filter(|i| w.v[*i].pos == PRE_M).collect();
    if left.len() > 1 { let (f, l) = (left[0], left[left.len() - 1]); w.v[f..=l].reverse(); let mut i = f; for j in f..=l { if w.v[j].cat == V_PRE { w.v[i..=j].reverse(); i = j + 1; } } }
}

// ---- the scripts of India ----
fn letter(g: &Glyph) -> bool { !g.is(JOINED) && matches!(g.cat, C | CS | RA | CM | V | PH | DOT) }
fn joiner(g: &Glyph) -> bool { !g.is(JOINED) && matches!(g.cat, NJ | J) }
fn halant(g: &Glyph) -> bool { !g.is(JOINED) && g.cat == H }
/// The sign that takes the vowel away, for each script; where the letter ra that floats above goes; does it need a joiner (1) or have a sign of its own (2); below forms only behind the letter
fn custom(s: &Script) -> (u32, u8, u8, bool) {
    match s { b"Deva" => (0x94d, 10, 0, false), b"Beng" => (0x9cd, AFTER_SUB, 0, false), b"Guru" => (0xa4d, BEFORE_SUB, 0, false), b"Gujr" => (0xacd, 10, 0, false), b"Orya" => (0xb4d, AFTER_MAIN, 0, false), b"Taml" => (0xbcd, AFTER_POST, 0, false), b"Telu" => (0xc4d, AFTER_POST, 1, true), b"Knda" => (0xccd, AFTER_POST, 0, true), _ => (0xd4d, AFTER_MAIN, 2, false) }
}
fn india_first(p: &Plan, w: &mut Work) {
    let s = &p.key.0;
    let (virama, _, reph, post_only) = custom(s);
    let free = !p.old && s != b"Mlym";
    let [rphf, pref, blwf, pstf, vatu] = [b"rphf", b"pref", b"blwf", b"pstf", b"vatu"].map(|t| if t == b"vatu" { let l = p.stages.iter().position(|s| s.then == Then::India2).unwrap_or(0); p.stages[l - 1].looks.clone() } else { p.of(t) });
    let f = w.f;
    let would = |l: &[Look], g: &[u16]| Work::would(f, l, g, free);
    // the font says which letters go below the one before them, or behind it
    let v = f.glyph(virama);
    if v != 0 {
        let mut known: Vec<(u16, u8)> = vec![];
        for g in &mut w.v {
            if g.pos != BASE_C { continue; }
            let c = g.g;
            g.pos = match known.iter().find(|k| k.0 == c) { Some(k) => k.1, None => {
                let any = |l: &[Look]| would(l, &[v, c]) || would(l, &[c, v]);
                let k = if any(&blwf) || any(&vatu) { BELOW_C } else if any(&pstf) || any(&pref) { POST_C } else { BASE_C };
                known.push((c, k));
                k
            } };
        }
    }
    circles(w, DOT, Some(REPHA));
    let bits = |t: &Tag| p.bit(t);
    for (a, e) in parts(&w.v) {
        if matches!(w.v[a].syl & 15, 3 | 5) { continue; }
        if s == b"Knda" && a + 3 <= e && !w.v[a].is(JOINED) && w.v[a].cat == RA && w.v[a + 1].cat == H && w.v[a + 2].cat == J { w.merge(a + 1, a + 3); w.v.swap(a + 1, a + 2); }
        // the letter that all others stand around
        let (mut base, mut limit, mut has) = (e, a, false);
        let g3 = |k: usize| w.v[a + k].g;
        if bits(b"rphf") != 0 && a + 3 <= e && (reph == 0 && !joiner(&w.v[a + 2]) || reph == 1 && w.v[a + 2].cat == J) {
            if would(&rphf, &[g3(0), g3(1)]) || reph == 1 && would(&rphf, &[g3(0), g3(1), g3(2)]) { limit += 2; while limit < e && joiner(&w.v[limit]) { limit += 1; } base = a; has = true; }
        } else if reph == 2 && w.v[a].cat == REPHA { limit += 1; while limit < e && joiner(&w.v[limit]) { limit += 1; } base = a; has = true; }
        let mut below = false;
        let mut i = e;
        while i > limit {
            i -= 1;
            if letter(&w.v[i]) {
                base = i;
                if w.v[i].pos != BELOW_C && (w.v[i].pos != POST_C || below) { break; }
                below |= w.v[i].pos == BELOW_C;
            } else if a < i && w.v[i].cat == J && w.v[i - 1].cat == H { break; }
        }
        if has && base == a && limit - base <= 2 { has = false; }
        let v = &mut w.v;
        for g in &mut v[a..base] { g.pos = g.pos.min(PRE_C); }
        if base < e { v[base].pos = BASE_C; }
        if has { v[a].pos = TO_REPH; }
        if p.old {
            let single = s == b"Knda";
            if let Some(i) = (base + 1..e).find(|i| v[*i].cat == H) {
                let mut j = e - 1;
                while j > i && !(letter(&v[j]) || single && v[j].cat == H) { j -= 1; }
                if j > i && v[j].cat != H { v[i..=j].rotate_left(1); }
            }
        }
        // signs go with what they belong to
        let mut last = 0;
        for i in a..e {
            let c = v[i].cat;
            if matches!(c, J | NJ | N | RS | CM | H) {
                v[i].pos = last;
                if c == H && last == PRE_M { if let Some(j) = (a..i).rev().find(|j| v[*j].pos != PRE_M) { v[i].pos = v[j].pos; } }
            } else if v[i].pos != SMVD { if c == MP && i > a && v[i - 1].cat == SM { v[i - 1].pos = v[i].pos; } last = v[i].pos; }
        }
        let mut last = base;
        for i in (base + 1).min(e)..e {
            if letter(&v[i]) { let to = v[i].pos; for g in &mut v[last + 1..i] { if g.pos < SMVD { g.pos = to; } } last = i; } else if matches!(v[i].cat, M | MP) { last = i; }
        }
        let mut order: Vec<usize> = (a..e).collect();
        order.sort_by_key(|i| v[*i].pos);
        let old: Vec<Glyph> = v[a..e].to_vec();
        for (k, i) in order.iter().enumerate() { v[a + k] = old[i - a]; }
        base = (a..e).find(|i| v[*i].pos == BASE_C).unwrap_or(e);
        let left: Vec<usize> = (a..base).filter(|i| v[*i].pos == PRE_M).collect();
        if left.len() > 1 {
            let (f, l) = (left[0], left[left.len() - 1]);
            v[f..=l].reverse();
            order[f - a..=l - a].reverse();
            let mut i = f;
            for j in f..=l { if matches!(v[j].cat, M | MP) { v[i..=j].reverse(); order[i - a..=j - a].reverse(); i = j + 1; } }
        }
        // clusters of all that has changed places behind the letter
        if p.old { w.merge(base, e); } else {
            let mut seen = vec![false; e - a];
            for i in base..e {
                if seen[i - a] { continue; }
                let (mut lo, mut hi, mut j) = (i, i, order[i - a]);
                while j != i { lo = lo.min(j); hi = hi.max(j); let n = order[j - a]; seen[j - a] = true; j = n; }
                w.merge(lo.max(base), hi + 1);
            }
        }
        // which features are for whom
        let v = &mut w.v;
        for g in &mut v[a..e] { if g.pos != TO_REPH { break; } g.mask |= bits(b"rphf"); }
        let pre = bits(b"half") | if !p.old && !post_only { bits(b"blwf") } else { 0 };
        for g in &mut v[a..base] { g.mask |= pre; }
        for g in &mut v[(base + 1).min(e)..e] { g.mask |= bits(b"blwf") | bits(b"abvf") | bits(b"pstf"); }
        if p.old && s == b"Deva" { for i in a..e { if i + 1 < base && v[i].cat == RA && v[i + 1].cat == H && (i + 2 == base || v[i + 2].cat != J) { let m = bits(b"blwf"); v[i].mask |= m; v[i + 1].mask |= m; } } }
        if bits(b"pref") != 0 && base + 2 < e { for i in base + 1..e - 1 { if would(&pref, &[v[i].g, v[i + 1].g]) { let m = bits(b"pref"); v[i].mask |= m; v[i + 1].mask |= m; break; } } }
        for i in a + 1..e { if joiner(&v[i]) { let no = v[i].cat == NJ; let mut j = i; loop { j -= 1; if no { v[j].mask &= !bits(b"half"); } if j <= a || letter(&v[j]) { break; } } } }
    }
}
fn india_last(p: &Plan, w: &mut Work, a: usize, e: usize) {
    let s = p.key.0;
    let (virama, to, ..) = custom(&s);
    let vg = w.f.glyph(virama);
    if vg != 0 { for g in &mut w.v[a..e] { if g.g == vg && g.is(JOINED) && g.is(PARTED) { g.cat = H; g.kind &= !(JOINED | PARTED); } } }
    let pref = p.bit(b"pref");
    let mut try_pref = pref != 0;
    let south = matches!(&s, b"Mlym" | b"Taml");
    let made = |g: &Glyph| g.is(JOINED) && !g.is(PARTED);
    let v = &mut w.v;
    let mut base = a;
    while base < e {
        if v[base].pos < BASE_C { base += 1; continue; }
        if try_pref && base + 1 < e {
            if let Some(i) = (base + 1..e).find(|i| v[*i].mask & pref != 0) {
                if !(v[i].is(CHANGED) && made(&v[i])) { base = i; while base < e && halant(&v[base]) { base += 1; } if base < e { v[base].pos = BASE_C; } try_pref = false; }
            }
            if base == e { break; }
        }
        if s == *b"Mlym" {
            let mut i = base + 1;
            while i < e {
                while i < e && joiner(&v[i]) { i += 1; }
                if i == e || !halant(&v[i]) { break; }
                i += 1;
                while i < e && joiner(&v[i]) { i += 1; }
                if i < e && letter(&v[i]) && v[i].pos == BELOW_C { base = i; v[base].pos = BASE_C; }
                i += 1;
            }
        }
        if a < base && v[base].pos > BASE_C { base -= 1; }
        break;
    }
    if base == e && a < base && v[base - 1].cat == J && !v[base - 1].is(JOINED) { base -= 1; }
    if base < e { while a < base && !v[base].is(JOINED) && matches!(v[base].cat, N | H) { base -= 1; } }
    // vowels that are written before the letter move as near to it as half letters allow
    if a + 1 < e && a < base {
        let mut to = if base == e { base.saturating_sub(2).max(a) } else { base - 1 };
        if !south {
            loop {
                while to > a && !(!v[to].is(JOINED) && matches!(v[to].cat, M | MP | H)) { to -= 1; }
                if halant(&v[to]) && v[to].pos != PRE_M { if to + 1 < e && v[to + 1].cat == J && to > a { to -= 1; continue; } } else { to = a; }
                break;
            }
        }
        if a < to && v[to].pos != PRE_M {
            let mut i = to;
            while i > a {
                if w.v[i - 1].pos == PRE_M { let from = i - 1; if from < base && base <= to { base -= 1; } w.v[from..=to].rotate_left(1); w.merge(to, e.min(base + 1)); to -= 1; }
                i -= 1;
            }
        } else if let Some(i) = (a..base).find(|i| v[*i].pos == PRE_M) { w.merge(i, e.min(base + 1)); }
    }
    // the ra that floats above
    let v = &w.v;
    if a + 1 < e && v[a].pos == TO_REPH && (v[a].cat == REPHA) != made(&v[a]) {
        let explicit = |v: &[Glyph]| { let i = (a + 1..base).find(|i| halant(&v[*i]))?; Some(if i + 1 < base && joiner(&v[i + 1]) { i + 1 } else { i }) };
        let by = match to {
            AFTER_POST => None,
            AFTER_MAIN => explicit(v).or_else(|| { let mut i = base; while i + 1 < e && v[i + 1].pos <= AFTER_MAIN { i += 1; } (i < e).then_some(i) }),
            AFTER_SUB => explicit(v).or_else(|| { let mut i = base; while i + 1 < e && !matches!(v[i + 1].pos, POST_C | AFTER_POST | SMVD) { i += 1; } (i < e).then_some(i) }),
            _ => explicit(v),
        };
        let by = by.or_else(|| explicit(v)).unwrap_or_else(|| {
            let mut i = e - 1;
            while i > a && v[i].pos == SMVD { i -= 1; }
            if halant(&v[i]) { i -= (base + 1..i).filter(|k| !v[*k].is(JOINED) && matches!(v[*k].cat, M | MP)).count(); }
            i
        });
        w.merge(a, by + 1);
        w.v[a..=by].rotate_left(1);
        if a < base && base <= by { base -= 1; }
    }
    // a consonant that goes before the letter
    if try_pref && base + 1 < e {
        if let Some(i) = (base + 1..e).find(|i| w.v[*i].mask & pref != 0).filter(|i| made(&w.v[*i])) {
            let v = &w.v;
            let mut to = base;
            if !south { while to > a && !(!v[to - 1].is(JOINED) && matches!(v[to - 1].cat, M | MP | H)) { to -= 1; } }
            if to > a && halant(&v[to - 1]) && to < e && joiner(&v[to]) { to += 1; }
            w.merge(to, i + 1);
            w.v[to..=i].rotate_right(1);
        }
    }
    if w.v[a].pos == PRE_M && (a == 0 || !matches!(w.v[a - 1].gc, 0..=8 | 16 | 18 | 19)) { let m = p.bit(b"init"); w.v[a].mask |= m; }
}
/// A vowel that stands for itself takes no signs that would make it look like another one: such a sign gets a circle.
fn vowels(f: &Font, s: &Script, v: &mut Vec<Glyph>) {
    if f.glyph(0x25cc) == 0 { return; }
    let bad = |a: u32, b: u32| match &s[..] {
        b"Deva" => match a { 0x905 => matches!(b, 0x93a | 0x93b | 0x93e | 0x945 | 0x946 | 0x949..=0x94c | 0x94f | 0x956 | 0x957), 0x906 => matches!(b, 0x93a | 0x945..=0x948), 0x909 => b == 0x941, 0x90f => matches!(b, 0x945..=0x947), _ => false },
        b"Beng" => matches!((a, b), (0x985, 0x9be) | (0x98b, 0x9c3) | (0x98c, 0x9e2)),
        b"Guru" => match a { 0xa05 => matches!(b, 0xa3e | 0xa48 | 0xa4c), 0xa72 => matches!(b, 0xa3f | 0xa40 | 0xa47), 0xa73 => matches!(b, 0xa41 | 0xa42 | 0xa4b), _ => false },
        b"Gujr" => match a { 0xa85 => matches!(b, 0xabe | 0xac5 | 0xac7..=0xac9 | 0xacb | 0xacc), 0xac5 => b == 0xabe, _ => false },
        b"Orya" => matches!((a, b), (0xb05, 0xb3e) | (0xb0f, 0xb57) | (0xb13, 0xb57)),
        b"Taml" => (a, b) == (0xb85, 0xbc2),
        b"Telu" => match a { 0xc12 => matches!(b, 0xc4c | 0xc55), 0xc3f | 0xc46 | 0xc4a => b == 0xc55, _ => false },
        b"Knda" => match a { 0xc89 | 0xc8b => b == 0xcbe, 0xc92 => b == 0xccc, _ => false },
        b"Mlym" => match a { 0xd07 | 0xd09 => b == 0xd57, 0xd0e => b == 0xd46, 0xd12 => matches!(b, 0xd3e | 0xd57), _ => false },
        b"Sinh" => match a { 0xd85 => matches!(b, 0xdcf..=0xdd1), 0xd8b | 0xd8f | 0xd94 => b == 0xddf, 0xd8d => b == 0xdd8, 0xd91 => matches!(b, 0xdca | 0xdd9 | 0xdda | 0xddc..=0xdde), _ => false },
        _ => false,
    };
    let mut i = 1;
    while i < v.len() { if bad(v[i - 1].c, v[i].c) { let g = glyph(0x25cc, v[i].cl); v.insert(i, g); i += 1; } i += 1; }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// Shapes the lines of a file (font, script, number of the language, r for right to left, text) and prints glyph, cluster, width and place of each: TINYDROID_SYS=<image> TINYDROID_LINES=<file>
    #[test]
    fn lines() {
        let (Ok(p), Ok(l)) = (std::env::var("TINYDROID_SYS"), std::env::var("TINYDROID_LINES")) else { return };
        uchar::open(Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice())).unwrap();
        let mut fonts: Vec<(String, Font)> = vec![];
        for l in std::fs::read_to_string(l).unwrap().lines() {
            let x: Vec<&str> = l.splitn(5, '\t').collect();
            if !fonts.iter().any(|f| f.0 == x[0]) { let (n, i) = x[0].split_once(':').unwrap_or((x[0], "0")); fonts.push((x[0].into(), Font::open(Box::leak(std::fs::read(n).unwrap().into_boxed_slice()), i.parse().unwrap(), n, 1).unwrap())); }
            let f = &fonts.iter().find(|f| f.0 == x[0]).unwrap().1;
            let c: Vec<(u32, u32)> = x[4].chars().enumerate().map(|(i, c)| (c as u32, i as u32)).collect();
            let g = shape(f, &c, x[1].as_bytes().try_into().unwrap(), language(x[2]), x[3] == "r", &None, (0, 0));
            println!("> {}", g.iter().filter(|g| g.g != u16::MAX).map(|g| format!("{}:{}:{}:{}:{}", g.g, g.cl, g.adv, g.x, g.y)).collect::<Vec<_>>().join(" "));
        }
    }
}
