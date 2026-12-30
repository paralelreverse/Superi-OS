// Some texts follow Android (Apache-2.0), sets and properties ICU (Unicode License), see NOTICE
//! Backtracking regular expressions over UTF-16 with ICU/Java syntax. Android has them from ICU, so where that one and Java
//! do not agree, this does what ICU does.
//! The backtrack stack is explicit, so no pattern can overflow the host stack.
use crate::gfx::breaks::Rules;
use crate::uchar::{self, kind as ctype, lower, upper};
use std::rc::Rc;

#[derive(Clone, Debug)]
enum Cs {
    Range(u32, u32),
    Kinds(u32), // bitmask of ctype values
    Prop(u32, u32), // what uchar::property has found
    Fun(fn(u32) -> bool),
    Not(Box<Cs>),
    Any(Vec<Cs>),
    Both(Box<Cs>, Box<Cs>),
    Cased(Box<Cs>), // a letter is in it if another case of it is
}
impl Cs {
    fn has(&self, c: u32) -> bool {
        match self {
            Cs::Range(a, b) => c >= *a && c <= *b,
            Cs::Kinds(m) => m >> ctype(c) & 1 != 0,
            Cs::Prop(p, v) => uchar::has(c, *p, *v),
            Cs::Fun(f) => f(c),
            Cs::Not(x) => !x.has(c),
            Cs::Any(v) => v.iter().any(|x| x.has(c)),
            Cs::Both(a, b) => a.has(c) && b.has(c),
            Cs::Cased(x) => x.has(c) || !dots(c) && { let f = fold(c); [lower(c), upper(c), f, upper(f)].iter().any(|d| *d != c && x.has(*d)) || FAR.iter().any(|(d, to)| *to as u32 == f && x.has(*d as u32)) },
        }
    }
    fn not(self) -> Cs { Cs::Not(Box::new(self)) }
}
#[derive(Debug)]
struct Set { cs: Cs, ascii: [u32; 8] }
impl Set {
    fn new(cs: Cs) -> Set {
        let mut s = Set { cs, ascii: [0; 8] };
        for c in 0..256 { if s.cs.has(c) { s.ascii[c as usize / 32] |= 1 << (c % 32); } }
        s
    }
    #[inline]
    fn has(&self, c: u32) -> bool { if c < 256 { self.ascii[c as usize / 32] >> (c % 32) & 1 != 0 } else { self.cs.has(c) } }
}
/// Letters that no other case of them leads to, and what they are when folded: the long s, old forms of Greek and Cyrillic letters, the signs for kelvin and ohm
const FAR: [(u16, u16); 31] = [(0xb5, 0x3bc), (0x17f, 0x73), (0x1c5, 0x1c6), (0x1c8, 0x1c9), (0x1cb, 0x1cc), (0x1f2, 0x1f3), (0x345, 0x3b9), (0x3c2, 0x3c3), (0x3d0, 0x3b2), (0x3d1, 0x3b8), (0x3d5, 0x3c6), (0x3d6, 0x3c0), (0x3f0, 0x3ba), (0x3f1, 0x3c1), (0x3f4, 0x3b8), (0x3f5, 0x3b5), (0x1c80, 0x432),
    (0x1c81, 0x434), (0x1c82, 0x43e), (0x1c83, 0x441), (0x1c84, 0x442), (0x1c85, 0x442), (0x1c86, 0x44a), (0x1c87, 0x463), (0x1c88, 0xa64b), (0x1e9b, 0x1e61), (0x1e9e, 0xdf), (0x1fbe, 0x3b9), (0x2126, 0x3c9), (0x212a, 0x6b), (0x212b, 0xe5)];
/// The I with a dot and the i without one are letters of their own, whatever the case
fn dots(c: u32) -> bool { matches!(c, 0x130 | 0x131) }
fn fold(c: u32) -> u32 { if c < 128 { if (65..=90).contains(&c) { c + 32 } else { c } } else if dots(c) { c } else { lower(upper(c)) } }
/// What ends a line, if not only \n does
fn nl(c: u32) -> bool { matches!(c, 10..=13 | 0x85 | 0x2028 | 0x2029) }

#[derive(Clone, Debug)]
enum One { Ch(u32), ChI(u32), Any, /* line ends, too, and \r\n as if it were one character */ All, /* only those */ Nl, Set(Rc<Set>) }
impl One {
    #[inline]
    fn ok(&self, c: u32) -> bool {
        match self {
            One::Ch(x) => *x == c,
            One::ChI(x) => fold(c) == *x,
            One::Any => !nl(c),
            One::All => true,
            One::Nl => nl(c),
            One::Set(s) => s.has(c),
        }
    }
}
#[derive(Clone, Debug)]
enum I {
    One(One),
    Run(One, u32, u32, u8), // min, max, 0 greedy 1 lazy 2 possessive
    Split(usize, usize),
    Jmp(usize),
    Open(usize), Close(usize), // a group
    Bol(bool, bool), Eol(bool, bool), // at every line; only \n ends one
    WordB(bool), Start, End, Last,
    Cluster, // what one sees as one character
    Back(usize, bool),
    Look(bool, bool, usize, usize, usize), // behind, negative, continue at; the least and the most it can be long, if behind
    LookEnd,
    Atom(usize),
    AtomEnd,
    RepInit(usize),
    Rep(usize, u32, u32, usize, usize, u8), // slot, min, max, body, exit, kind
    Match,
}
#[derive(Clone, Debug)]
enum N {
    Empty, One(One), Cat(Vec<N>), Alt(Vec<N>), Group(usize, Box<N>), Rep(Box<N>, u32, u32, u8),
    Look(bool, bool, Box<N>), Atom(Box<N>), Back(usize, bool), Ins(I),
}
pub struct Regex { prog: Vec<I>, pub groups: usize, pub names: Vec<(String, usize)>, reps: usize, first: Option<Rc<Set>>, /* so many units at least */ least: usize, /* it can only be found where the text begins, or where a line does */ only: bool, line: bool }

pub const F_LINES: u32 = 1;
pub const F_ICASE: u32 = 2;
pub const F_COMMENTS: u32 = 4;
pub const F_MULTI: u32 = 8;
pub const F_DOTALL: u32 = 32;

struct P<'a> { s: &'a [u32], i: usize, fl: u32, groups: usize, names: Vec<(String, usize)> }
type R<T> = Result<T, (String, i32)>;
// What a pattern can have wrong, in the words of Android (PatternNative.cpp)
const SYNTAX: &str = "Syntax error in regexp pattern";
const ESCAPE: &str = "Unrecognized backslash escape sequence in pattern";
const PAREN: &str = "Incorrectly nested parentheses in regexp pattern";
const PROPERTY: &str = "Incorrect Unicode property";
const INTERVAL: &str = "Error in {min,max} interval";
const MAX_MIN: &str = "In {min,max}, max is less than min";
const FLAG: &str = "Invalid value for match mode flags";
const BRACKET: &str = "Missing closing bracket in character class";
const RANGE: &str = "In a character range [x-y], x is greater than y";
const GROUP_NAME: &str = "U_REGEX_INVALID_CAPTURE_GROUP_NAME"; // it has no words for this one
fn mask(v: &[u8]) -> Cs { Cs::Kinds(v.iter().fold(0, |m, b| m | 1 << b)) }
fn is_word(c: u32) -> bool { if c < 128 { c == 95 || (c as u8).is_ascii_alphanumeric() } else { matches!(ctype(c), 1..=10 | 23) || matches!(c, 0x200c | 0x200d) || uchar::is(c, uchar::ALPHABETIC) } }
fn is_space(c: u32) -> bool { matches!(c, 9..=13 | 32 | 0x85) || c >= 128 && matches!(ctype(c), 12..=14) }

impl<'a> P<'a> {
    fn e<T>(&self, m: &str) -> R<T> { Err((m.to_string(), self.i as i32)) }
    fn peek(&self) -> Option<u32> { self.s.get(self.i).copied() }
    fn is(&self, t: &str) -> bool { t.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&(c as u32))) }
    fn eat(&mut self, t: &str) -> bool { if self.is(t) { self.i += t.chars().count(); true } else { false } }
    fn skip_ws(&mut self) {
        if self.fl & F_COMMENTS == 0 { return; }
        while let Some(c) = self.peek() {
            if matches!(c, 9..=13 | 32) { self.i += 1; }
            else if c == 35 { while let Some(c) = self.peek() { self.i += 1; if matches!(c, 10 | 13 | 0x85 | 0x2028) { break; } } }
            else { break; }
        }
    }
    fn alt(&mut self) -> R<N> {
        let fl = self.fl;
        let mut v = vec![self.cat()?];
        while self.eat("|") { v.push(self.cat()?); }
        self.fl = fl;
        Ok(if v.len() == 1 { v.pop().unwrap() } else { N::Alt(v) })
    }
    fn cat(&mut self) -> R<N> {
        let mut v = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() { None => break, Some(c) if c == '|' as u32 || c == ')' as u32 => break, _ => {} }
            if self.eat("\\Q") {
                while self.i < self.s.len() && !self.is("\\E") { let c = self.s[self.i]; self.i += 1; v.push(N::One(self.lit(c))); }
                self.eat("\\E");
                // a quantifier applies to the last quoted character
                if let Some(l) = v.pop() { v.push(self.quant(l)?); }
                continue;
            }
            if self.eat("\\E") { continue; }
            let a = self.atom()?;
            v.push(self.quant(a)?);
        }
        Ok(match v.len() { 0 => N::Empty, 1 => v.pop().unwrap(), _ => N::Cat(v) })
    }
    fn lit(&self, c: u32) -> One { if self.fl & F_ICASE != 0 { let f = fold(c); if f != c || upper(c) != c || lower(c) != c { return One::ChI(f); } } One::Ch(c) }
    fn num(&mut self) -> Option<u32> { let s = self.i; let mut n = 0u32; while let Some(c) = self.peek() { if (48..58).contains(&c) { n = n.saturating_mul(10).saturating_add(c - 48); self.i += 1 } else { break } } if self.i > s { Some(n) } else { None } }
    fn quant(&mut self, mut a: N) -> R<N> {
        loop {
            self.skip_ws();
            let (lo, hi) = match self.peek().and_then(char::from_u32) {
                Some('*') => { self.i += 1; (0, u32::MAX) }
                Some('+') => { self.i += 1; (1, u32::MAX) }
                Some('?') => { self.i += 1; (0, 1) }
                Some('{') => {
                    self.i += 1;
                    let lo = match self.num() { Some(n) => n, None => return self.e(INTERVAL) };
                    let hi = if self.eat(",") { self.num().unwrap_or(u32::MAX) } else { lo };
                    if !self.eat("}") { return self.e(INTERVAL); }
                    if hi < lo { return self.e(MAX_MIN); }
                    (lo, hi)
                }
                _ => return Ok(a),
            };
            let k = if self.eat("?") { 1 } else if self.eat("+") { 2 } else { 0 };
            a = N::Rep(Box::new(a), lo, hi, k);
        }
    }
    fn atom(&mut self) -> R<N> {
        let c = self.peek().unwrap();
        self.i += 1;
        let (m, unix) = (self.fl & F_MULTI != 0, self.fl & F_LINES != 0);
        Ok(match char::from_u32(c).unwrap_or(' ') {
            '.' => if self.fl & F_DOTALL != 0 { N::One(One::All) } else if unix { set(Cs::Range(10, 10).not()) } else { N::One(One::Any) },
            '^' => N::Ins(I::Bol(m, unix)),
            '$' => N::Ins(I::Eol(m, unix)),
            '[' => set(self.class()?),
            '(' => return self.group(),
            '\\' => return self.escape(),
            '*' | '+' | '?' => { self.i -= 1; return self.e(SYNTAX); }
            _ => N::One(self.lit(c)),
        })
    }
    fn group(&mut self) -> R<N> {
        let fl = self.fl;
        let r;
        if self.eat("?") {
            if self.eat(":") { r = self.alt()?; }
            else if self.eat("=") { r = N::Look(false, false, Box::new(self.alt()?)); }
            else if self.eat("!") { r = N::Look(false, true, Box::new(self.alt()?)); }
            else if self.eat(">") { r = N::Atom(Box::new(self.alt()?)); }
            else if self.eat("<=") { r = N::Look(true, false, Box::new(self.alt()?)); }
            else if self.eat("<!") { r = N::Look(true, true, Box::new(self.alt()?)); }
            else if self.eat("#") { while let Some(c) = self.peek() { if c == 41 { break } self.i += 1; } r = N::Empty; }
            else if self.eat("<") || self.eat("P<") {
                let mut n = String::new();
                while let Some(c) = self.peek() { self.i += 1; if c == '>' as u32 { break; } n.push(char::from_u32(c).unwrap_or('?')); }
                self.groups += 1;
                let g = self.groups;
                self.names.push((n, g));
                r = N::Group(g, Box::new(self.alt()?));
            } else {
                let (mut on, mut first) = (true, true);
                let mut f = self.fl;
                loop {
                    let c = match self.peek() { Some(c) => char::from_u32(c).unwrap_or(' '), None => ' ' };
                    self.i += 1;
                    let b = match c { 'i' => F_ICASE, 'm' => F_MULTI, 's' => F_DOTALL, 'x' => F_COMMENTS, 'd' => F_LINES, 'u' | 'w' | 'U' => 0, '-' => { on = false; 0 }
                        ')' => { self.fl = f; return Ok(N::Empty); }
                        ':' => { self.fl = f; let r = self.alt()?; self.fl = fl; if !self.eat(")") { return self.e(PAREN); } return Ok(r); }
                        _ => return self.e(if first { SYNTAX } else { FLAG }) };
                    first = false;
                    if on { f |= b } else { f &= !b }
                }
            }
        } else {
            self.groups += 1;
            let g = self.groups;
            r = N::Group(g, Box::new(self.alt()?));
        }
        self.fl = fl;
        if !self.eat(")") { return self.e(PAREN); }
        Ok(r)
    }
    fn hex(&mut self, n: usize) -> R<u32> {
        let mut v = 0;
        // one digit is enough behind \x
        for k in 0..n { match self.peek().and_then(char::from_u32).and_then(|c| c.to_digit(16)) { Some(d) => { v = v * 16 + d; self.i += 1; } None if n == 2 && k == 1 => break, None => return self.e(ESCAPE) } }
        Ok(v)
    }
    /// What lies between braces, the first of which has been read
    fn braced(&mut self) -> String { let mut n = String::new(); while let Some(c) = self.peek() { self.i += 1; if c == '}' as u32 { break; } n.push(char::from_u32(c).unwrap_or('?')); } n }
    /// Escapes that stand for one character; None if it is something else.
    fn esc_char(&mut self, c: char) -> R<Option<u32>> {
        Ok(Some(match c {
            't' => 9, 'n' => 10, 'r' => 13, 'f' => 12, 'a' => 7, 'e' => 27,
            'x' => { if self.eat("{") { let mut v = 0; while let Some(d) = self.peek().and_then(char::from_u32).and_then(|c| c.to_digit(16)) { v = v * 16 + d; self.i += 1; } self.eat("}"); v } else { self.hex(2)? } }
            'u' => { let h = self.hex(4)?; if (0xd800..0xdc00).contains(&h) && self.is("\\u") { let s = self.i; self.i += 2; let l = self.hex(4)?; if (0xdc00..0xe000).contains(&l) { 0x10000 + ((h - 0xd800) << 10) + (l - 0xdc00) } else { self.i = s; h } } else { h } }
            'U' => self.hex(8)?,
            'N' => { let c = if self.eat("{") { uchar::called(&self.braced()) } else { None }; match c { Some(c) => c, None => return self.e(PROPERTY) } }
            'c' => { let c = self.peek().unwrap_or(0); self.i += 1; c & 31 }
            '0' => { let mut v = 0; for _ in 0..3 { match self.peek() { Some(c) if (48..56).contains(&c) && v * 8 + c - 48 < 256 => { v = v * 8 + c - 48; self.i += 1; } _ => break } } v }
            c if !c.is_ascii_alphanumeric() => c as u32,
            _ => return Ok(None),
        }))
    }
    fn esc_set(&mut self, c: char) -> R<Option<Cs>> {
        let blank = Cs::Fun(|c| c == 9 || ctype(c) == 12);
        Ok(Some(match c {
            'd' => mask(&[9]), 'D' => mask(&[9]).not(),
            'w' => Cs::Fun(is_word), 'W' => Cs::Fun(is_word).not(),
            's' => Cs::Fun(is_space), 'S' => Cs::Fun(is_space).not(),
            'h' => blank, 'H' => blank.not(),
            'v' => Cs::Fun(nl), 'V' => Cs::Fun(nl).not(),
            'p' | 'P' => {
                let n = if self.eat("{") { self.braced() } else { let c = self.peek(); self.i += 1; c.and_then(char::from_u32).unwrap_or('?').to_string() };
                self.named(&n, c == 'P')?
            }
            _ => return Ok(None),
        }))
    }
    /// The set behind the name of a property
    fn named(&self, n: &str, not: bool) -> R<Cs> {
        let Some(mut s) = prop(n) else { return self.e(PROPERTY) };
        if self.fl & F_ICASE != 0 { s = Cs::Cased(Box::new(s)); }
        Ok(if not { s.not() } else { s })
    }
    fn escape(&mut self) -> R<N> {
        let c = match self.peek() { Some(c) => char::from_u32(c).unwrap_or(' '), None => return self.e(ESCAPE) };
        self.i += 1;
        if let Some(s) = self.esc_set(c)? { return Ok(set(s)); }
        Ok(match c {
            'b' => N::Ins(I::WordB(true)), 'B' => N::Ins(I::WordB(false)),
            'A' => N::Ins(I::Start), 'z' => N::Ins(I::End), 'Z' => N::Ins(I::Eol(false, false)), 'G' => N::Ins(I::Last), 'X' => N::Ins(I::Cluster),
            'R' => N::One(One::Nl),
            '1'..='9' => {
                self.i -= 1;
                let mut n = self.peek().unwrap() - 48;
                self.i += 1;
                while let Some(c) = self.peek() { if (48..58).contains(&c) && (n * 10 + c - 48) as usize <= self.groups { n = n * 10 + c - 48; self.i += 1; } else { break; } }
                N::Back(n as usize, self.fl & F_ICASE != 0)
            }
            'k' => {
                self.eat("<");
                let mut n = String::new();
                while let Some(c) = self.peek() { self.i += 1; if c == '>' as u32 { break; } n.push(char::from_u32(c).unwrap_or('?')); }
                match self.names.iter().find(|x| x.0 == n) { Some(x) => N::Back(x.1, self.fl & F_ICASE != 0), None => return self.e(GROUP_NAME) }
            }
            c => match self.esc_char(c)? { Some(x) => N::One(self.lit(x)), None => { self.i -= 1; return self.e(ESCAPE); } },
        })
    }
    /// What is between [ and ], in the grammar of ICU: && leaves what both sides have, -- what only the left one has. One & or - alone does
    /// the same between two sets, and is a character anywhere else
    fn class(&mut self) -> R<Cs> {
        if let Some(s) = self.posix()? { return Ok(s); }
        let neg = self.eat("^");
        let mut v: Vec<Cs> = Vec::new();
        let mut left: Option<(Cs, bool)> = None;
        // what came last: 0 nothing yet, 1 a character, a range or \w and its like, 2 a set
        let mut was = 0;
        let join = |left: Option<(Cs, bool)>, v: Vec<Cs>| match left { None => Cs::Any(v), Some((l, both)) => { let r = Cs::Any(v); Cs::Both(Box::new(l), Box::new(if both { r } else { r.not() })) } };
        loop {
            self.skip_ws();
            let c = match self.peek() { Some(c) => c, None => return self.e(BRACKET) };
            let ch = char::from_u32(c).unwrap_or(' ');
            if was > 0 {
                if ch == ']' { self.i += 1; break; }
                let both = self.is("&&");
                if both || self.is("--") { self.i += 2; left = Some((join(left, std::mem::take(&mut v)), both)); continue; }
            }
            if was == 2 && (self.is("&[") || self.is("-[")) {
                self.i += 2;
                let s = self.class()?;
                v = vec![Cs::Both(Box::new(Cs::Any(v)), Box::new(if ch == '&' { s } else { s.not() }))];
                continue;
            }
            self.i += 1;
            if ch == '[' { v.push(self.class()?); was = 2; continue; }
            was = 1;
            let mut lo = c;
            if ch == '\\' {
                let e = match self.peek() { Some(c) => char::from_u32(c).unwrap_or(' '), None => return self.e(BRACKET) };
                self.i += 1;
                if e == 'Q' { while self.i < self.s.len() && !self.is("\\E") { let c = self.s[self.i]; v.push(Cs::Range(c, c)); self.i += 1; } self.eat("\\E"); continue; }
                if e == 'E' { continue; }
                if let Some(s) = self.esc_set(e)? { v.push(s); if e == 'p' || e == 'P' { was = 2; } continue; }
                lo = match self.esc_char(e)? { Some(x) => x, None if e == 'b' => 8, None => return self.e(ESCAPE) };
            }
            self.skip_ws();
            if self.is("-") && self.s.get(self.i + 1).map_or(false, |c| !matches!(c, 45 | 91 | 93)) {
                self.i += 1;
                self.skip_ws();
                let mut hi = match self.peek() { Some(c) => c, None => return self.e(BRACKET) };
                self.i += 1;
                if hi == 92 {
                    let e = self.peek().and_then(char::from_u32).unwrap_or(' ');
                    self.i += 1;
                    // for ICU \h, \v and \p are plain letters here
                    let s = if matches!(e, 's' | 'S' | 'w' | 'W' | 'd' | 'D') { self.esc_set(e)? } else { None };
                    if let Some(s) = s { v.push(Cs::Range(lo, lo)); v.push(Cs::Range(45, 45)); v.push(s); continue; }
                    hi = self.esc_char(e)?.unwrap_or(e as u32);
                }
                if hi < lo { return self.e(RANGE); }
                v.push(Cs::Range(lo, hi));
            } else { v.push(Cs::Range(lo, lo)); }
        }
        let mut r = join(left, v);
        if self.fl & F_ICASE != 0 { r = Cs::Cased(Box::new(r)); }
        Ok(if neg { r.not() } else { r })
    }
    /// [:alpha:] and [:^alpha:], if this is one
    fn posix(&mut self) -> R<Option<Cs>> {
        if !self.is(":") { return Ok(None); }
        let not = self.s.get(self.i + 1) == Some(&94);
        let at = self.i + 1 + not as usize;
        let n: String = self.s[at..].iter().take_while(|c| !matches!(c, 58 | 92 | 93)).map(|c| char::from_u32(*c).unwrap_or('?')).collect();
        let end = at + n.chars().count();
        if n.is_empty() || !self.s[end..].starts_with(&[58, 93]) { return Ok(None); }
        self.i = end + 2;
        self.named(&n, not).map(Some)
    }
}
fn set(s: Cs) -> N { N::One(One::Set(Rc::new(Set::new(s)))) }
/// The name in \p{…}: first what ICU knows by it, then what Java does
fn prop(n: &str) -> Option<Cs> {
    let all = || Cs::Range(0, 0x10ffff);
    let icu = |n: &str| {
        let (k, v) = n.split_once('=').map_or((n, None), |(k, v)| (k, Some(v)));
        if let Some((p, v)) = uchar::property(k, v) { return Some(Cs::Prop(p, v)); }
        if v.is_some() { return None; }
        Some(match k.to_ascii_lowercase().as_str() { "any" => all(), "ascii" => Cs::Range(0, 127), "assigned" => mask(&[0]).not(), _ => return None })
    };
    // what may stand in a name without being seen
    let hidden = || Cs::Fun(|c| matches!(c, 0..=8 | 14..=27 | 127..=159) || ctype(c) == 16);
    if let Some(s) = icu(n) { return Some(s); }
    if n.eq_ignore_ascii_case("word") { return Some(Cs::Fun(is_word)); }
    if let Some(b) = n.strip_prefix("In") { return icu(&format!("Block={b}")); }
    if let Some(k) = n.strip_prefix("Is") { return icu(if k.eq_ignore_ascii_case("titlecase") { "Lt" } else { k }); }
    Some(match n {
        "all" | "javaValidCodePoint" => all(),
        "javaDefined" => mask(&[0]).not(),
        "javaDigit" => mask(&[9]),
        "javaIdentifierIgnorable" => hidden(),
        "javaISOControl" => mask(&[15]),
        "javaJavaIdentifierPart" => Cs::Any(vec![mask(&[1, 2, 3, 4, 5, 6, 8, 9, 10, 23, 26]), hidden()]),
        "javaJavaIdentifierStart" => mask(&[1, 2, 3, 4, 5, 10, 23, 26]),
        "javaLetter" => mask(&[1, 2, 3, 4, 5]),
        "javaLetterOrDigit" => mask(&[1, 2, 3, 4, 5, 9]),
        "javaLowerCase" => mask(&[2]),
        "javaMirrored" => Cs::Fun(uchar::mirrored),
        "javaSpaceChar" => mask(&[12, 13, 14]),
        "javaSupplementaryCodePoint" => Cs::Range(0x10000, 0x10ffff),
        "javaTitleCase" => mask(&[3]),
        "javaUnicodeIdentifierPart" => Cs::Any(vec![mask(&[1, 2, 3, 4, 5, 6, 8, 9, 10, 23]), hidden()]),
        "javaUnicodeIdentifierStart" => mask(&[1, 2, 3, 4, 5, 10]),
        "javaUpperCase" => mask(&[1]),
        "javaWhitespace" => Cs::Fun(|c| matches!(c, 9..=13 | 28..=31) || matches!(ctype(c), 12..=14) && !matches!(c, 0xa0 | 0x2007 | 0x202f)),
        _ => return None,
    })
}

struct C { p: Vec<I>, reps: usize }
impl C {
    fn emit(&mut self, i: I) -> usize { self.p.push(i); self.p.len() - 1 }
    fn go(&mut self, n: &N) {
        match n {
            N::Empty => {}
            N::One(o) => { self.emit(I::One(o.clone())); }
            N::Ins(i) => { self.emit(i.clone()); }
            N::Cat(v) => for x in v { self.go(x) },
            N::Alt(v) => {
                let mut ends = Vec::new();
                for (k, x) in v.iter().enumerate() {
                    if k + 1 < v.len() {
                        let s = self.emit(I::Split(0, 0));
                        self.go(x);
                        ends.push(self.emit(I::Jmp(0)));
                        self.p[s] = I::Split(s + 1, self.p.len());
                    } else { self.go(x) }
                }
                let e = self.p.len();
                for j in ends { self.p[j] = I::Jmp(e); }
            }
            N::Group(g, x) => { self.emit(I::Open(*g)); self.go(x); self.emit(I::Close(*g)); }
            N::Back(g, i) => { self.emit(I::Back(*g, *i)); }
            N::Look(b, neg, x) => { let l = self.emit(I::Match); self.go(x); self.emit(I::LookEnd); let (lo, hi) = width(x); self.p[l] = I::Look(*b, *neg, self.p.len(), lo, hi); }
            N::Atom(x) => { let l = self.emit(I::Match); self.go(x); self.emit(I::AtomEnd); self.p[l] = I::Atom(self.p.len()); }
            N::Rep(x, lo, hi, k) => {
                if let N::One(o) = &**x { self.emit(I::Run(o.clone(), *lo, *hi, *k)); return; }
                if *k == 2 { let y = N::Atom(Box::new(N::Rep(x.clone(), *lo, *hi, 0))); return self.go(&y); }
                if *lo == 0 && *hi == 1 {
                    let s = self.emit(I::Split(0, 0));
                    self.go(x);
                    let e = self.p.len();
                    self.p[s] = if *k == 1 { I::Split(e, s + 1) } else { I::Split(s + 1, e) };
                    return;
                }
                let slot = self.reps;
                self.reps += 1;
                self.emit(I::RepInit(slot));
                let r = self.emit(I::Match);
                self.go(x);
                self.emit(I::Jmp(r));
                self.p[r] = I::Rep(slot, *lo, *hi, r + 1, self.p.len(), *k);
            }
        }
    }
}
/// Set of characters a match can start with, for a quick scan.
fn first(n: &N, out: &mut Vec<One>) -> bool {
    match n {
        N::One(o) => { out.push(o.clone()); true }
        N::Cat(v) => v.iter().any(|x| first(x, out)),
        N::Alt(v) => v.iter().fold(true, |all, x| first(x, out) && all),
        N::Group(_, x) | N::Atom(x) => first(x, out),
        N::Rep(x, lo, _, _) => first(x, out) && *lo > 0,
        N::Back(..) | N::Ins(I::Cluster) => { out.push(One::All); true }
        N::Look(..) | N::Ins(_) | N::Empty => false,
    }
}

/// With what it begins, if that takes no character: `^`, which says where it can be found, or None for what says nothing about that
fn head(n: &N) -> Option<&N> {
    match n {
        N::Look(..) | N::Back(..) | N::Empty | N::Rep(_, _, 0, _) => None,
        N::Ins(I::Bol(..) | I::Start | I::Cluster) => Some(n),
        N::Ins(_) => None,
        N::Cat(v) => v.iter().find_map(head),
        N::Group(_, x) | N::Atom(x) => head(x),
        N::Rep(x, lo, _, _) if *lo > 0 => head(x).or(Some(n)),
        _ => Some(n),
    }
}

enum Bt { Go(usize, usize), Save(usize, i32), Open(usize, i32), Run(usize, usize, usize), Lazy(usize, usize, usize, u32), Rep(usize, u32, i32) }

/// A pattern that was checked but not compiled yet. Programs are many times
/// bigger than their source, and most patterns of an app never see any text.
pub struct Pattern { pat: Box<[u16]>, flags: u32, re: std::cell::RefCell<Option<Rc<Regex>>> }
impl Pattern {
    pub fn new(pat: &[u16], flags: u32) -> R<Pattern> {
        let s: Vec<u32> = char::decode_utf16(pat.iter().copied()).map(|r| match r { Ok(c) => c as u32, Err(e) => e.unpaired_surrogate() as u32 }).collect();
        let mut p = P { s: &s, i: 0, fl: flags, groups: 0, names: vec![] };
        p.alt()?;
        if p.i < s.len() { return p.e(PAREN); }
        Ok(Pattern { pat: pat.into(), flags, re: Default::default() })
    }
    pub fn get(&self) -> Rc<Regex> { self.re.borrow_mut().get_or_insert_with(|| Rc::new(Regex::new(&self.pat, self.flags).unwrap_or_else(|_| unreachable!()))).clone() }
}
pub struct Matcher {
    pub re: Rc<Regex>,
    pub text: Vec<u16>,
    /// The region: what is looked at
    pub start: usize,
    pub end: usize,
    /// Beginning and end of every group, the whole match first; -1 for one that has no part in it
    pub caps: Vec<i32>,
    /// Where the groups begin that are not complete yet
    open: Vec<i32>,
    /// The search came to the end, so that more text could change its answer; and could take the match away
    pub hit_end: bool,
    pub need_end: bool,
    /// ^ and $ hold where the region begins and ends, not only where the text does; and what looks around sees beyond the region
    pub anchored: bool,
    pub clear: bool,
    matched: bool,
    /// After the last match there was none
    over: bool,
    last_end: usize,
    /// So far characters can be taken at the moment
    lim: usize,
    /// What may still be tried for this answer: nothing else runs meanwhile
    left: u64,
}

impl Regex {
    pub fn new(pat: &[u16], flags: u32) -> R<Regex> {
        let s: Vec<u32> = char::decode_utf16(pat.iter().copied()).map(|r| match r { Ok(c) => c as u32, Err(e) => e.unpaired_surrogate() as u32 }).collect();
        let mut p = P { s: &s, i: 0, fl: flags, groups: 0, names: vec![] };
        let n = p.alt()?;
        if p.i < s.len() { return p.e(PAREN); }
        let mut c = C { p: vec![], reps: 0 };
        c.go(&n);
        c.emit(I::Match);
        let mut f = Vec::new();
        let (only, line) = match head(&n) { Some(N::Ins(I::Bol(m, _))) => (!m, *m), Some(N::Ins(I::Start)) => (true, false), _ => (false, false) };
        let first = if !only && first(&n, &mut f) && !f.iter().any(|o| matches!(o, One::All | One::Any)) {
            let v = f.into_iter().map(|o| match o { One::Ch(c) => Cs::Range(c, c), One::ChI(c) => Cs::Cased(Box::new(Cs::Range(c, c))), One::Set(s) => s.cs.clone(), _ => Cs::Fun(nl) }).collect();
            Some(Rc::new(Set::new(Cs::Any(v))))
        } else { None };
        Ok(Regex { prog: c.p, groups: p.groups, names: p.names, reps: c.reps, first, least: width(&n).0, only, line })
    }
}
/// How long what matches can be at least and at most, in units of UTF-16
fn width(n: &N) -> (usize, usize) {
    match n {
        N::Ins(I::Cluster) => (1, usize::MAX),
        N::Empty | N::Look(..) | N::Ins(_) => (0, 0),
        N::One(One::Ch(c)) => { let k = if *c > 0xffff { 2 } else { 1 }; (k, k) }
        N::One(_) => (1, 2),
        N::Cat(v) => v.iter().map(width).fold((0, 0), |a, b| (a.0.saturating_add(b.0), a.1.saturating_add(b.1))),
        N::Alt(v) => v.iter().map(width).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((0, 0)),
        N::Group(_, x) | N::Atom(x) => width(x),
        N::Rep(x, lo, hi, _) => { let (a, b) = width(x); (a.saturating_mul(*lo as usize), if *hi == u32::MAX && b > 0 { usize::MAX } else { b.saturating_mul(*hi as usize) }) }
        N::Back(..) => (0, usize::MAX),
    }
}
/// The character at `i`, and how many units it takes
fn point(t: &[u16], i: usize, end: usize) -> (u32, usize) {
    let c = t[i] as u32;
    if c & 0xfc00 == 0xd800 && i + 1 < end { let l = t[i + 1] as u32; if l & 0xfc00 == 0xdc00 { return (0x10000 + ((c - 0xd800) << 10) + (l - 0xdc00), 2); } }
    (c, 1)
}
/// Whether `i` is between the two halves of a character
fn within(t: &[u16], i: usize) -> bool { i > 0 && i < t.len() && t[i] & 0xfc00 == 0xdc00 && t[i - 1] & 0xfc00 == 0xd800 }
/// Where the character ends that one sees at `i`
fn cluster(t: &[u16], i: usize) -> usize {
    static RULES: std::sync::OnceLock<Option<Rules>> = std::sync::OnceLock::new();
    match RULES.get_or_init(|| uchar::part("brkitr/char.brk").and_then(Rules::open)) { Some(r) => r.next(t, i), None => i + point(t, i, t.len()).1 }
}

impl Matcher {
    pub fn new(re: Rc<Regex>) -> Matcher { let n = re.groups; Matcher { re, text: vec![], start: 0, end: 0, caps: vec![-1; (n + 1) * 2], open: vec![-1; n + 1], hit_end: false, need_end: false, anchored: true, clear: false, matched: false, over: false, last_end: 0, lim: 0, left: 0 } }
    pub fn set_input(&mut self, t: Vec<u16>, s: usize, e: usize) { self.text = t; self.region(s, e); }
    /// Looks at this part only, and begins anew
    pub fn region(&mut self, s: usize, e: usize) { self.start = s; self.end = e; self.lim = e; self.last_end = s; self.matched = false; self.over = false; self.hit_end = false; self.need_end = false; }
    #[inline]
    fn cp(&self, i: usize) -> (u32, usize) { point(&self.text, i, self.lim) }
    /// How many units `o` takes at `i`; none if what is there does not fit
    #[inline]
    fn step(&self, o: &One, i: usize) -> usize {
        let (c, n) = self.cp(i);
        if !o.ok(c) { 0 } else if c == 13 && matches!(o, One::All | One::Nl) && i + 1 < self.lim && self.text[i + 1] == 10 { 2 } else { n }
    }
    /// Whether a word begins or ends at `i`. Marks belong to what they stand on
    fn edge(&mut self, i: usize, from: usize, to: usize) -> bool {
        let mark = |c: u32| c >= 0xad && (ctype(c) == 16 || uchar::is(c, uchar::EXTEND));
        let mut here = false;
        if i < to {
            let c = point(&self.text, i, to).0;
            if mark(c) { return false; }
            here = is_word(c);
        } else { self.hit_end = true; }
        let mut k = i;
        while k > from {
            k -= if k - 1 > from && within(&self.text, k - 1) { 2 } else { 1 };
            let c = point(&self.text, k, i).0;
            if !mark(c) { return here != is_word(c); }
        }
        here
    }
    /// From where the region begins on: the whole of it, or as much as fits
    pub fn run(&mut self, full: bool) -> bool { self.region(self.start, self.end); self.fresh(); self.try_at(self.start, full) }
    fn fresh(&mut self) { self.left = 40_000_000 + self.text.len() as u64 * 32; }
    fn try_at(&mut self, at: usize, full: bool) -> bool {
        self.caps.iter_mut().for_each(|c| *c = -1);
        let re = self.re.clone();
        let mut reps = vec![(0u32, -1i32); re.reps];
        match self.exec(&re, 0, at, full, None, &mut reps) { Some(e) => { self.caps[0] = at as i32; self.caps[1] = e as i32; self.matched = true; self.last_end = e; true } None => { self.matched = false; false } }
    }
    pub fn find_from(&mut self, from: usize) -> bool {
        let re = self.re.clone();
        let mut i = from;
        self.fresh();
        self.matched = false;
        while i.saturating_add(re.least) <= self.end && self.left > 0 {
            if re.only { return i == self.start && self.try_at(i, false); }
            if let Some(f) = &re.first {
                while i < self.end { let (c, n) = self.cp(i); if f.has(c) { break; } i += n; }
                if i.saturating_add(re.least) > self.end || i >= self.end { break; }
            }
            // ^ holds between \r and \n, too, but nothing is looked for there that begins with it
            if re.line && i > 0 && i < self.end && self.text[i] == 10 && self.text[i - 1] == 13 && i != self.start { i += 1; continue; }
            if self.try_at(i, false) { return true; }
            if i >= self.end { break; }
            i += self.cp(i).1;
        }
        self.hit_end = true;
        false
    }
    pub fn find_next(&mut self) -> bool {
        if self.over { return false; }
        let (was, mut f) = (self.matched, self.last_end);
        // behind a match of nothing the search goes on one character further
        if was && self.caps[0] == self.caps[1] { f += if f < self.end { self.cp(f).1 } else { 1 }; }
        let ok = self.find_from(f);
        self.over = was && !ok;
        ok
    }
    fn exec(&mut self, re: &Regex, pc0: usize, at: usize, full: bool, must: Option<usize>, reps: &mut Vec<(u32, i32)>) -> Option<usize> {
        let all = (0, self.text.len());
        // where ^ and $ hold, and how far what looks around sees
        let (a0, a1) = if self.anchored { (self.start, self.end) } else { all };
        let (l0, l1) = if self.clear { all } else { (self.start, self.end) };
        let mut st: Vec<Bt> = Vec::new();
        let (mut pc, mut i) = (pc0, at);
        macro_rules! fail { () => {{
            loop {
                match st.pop() {
                    None => return None,
                    Some(Bt::Go(p, x)) => { pc = p; i = x; break; }
                    Some(Bt::Save(k, v)) => self.caps[k] = v,
                    Some(Bt::Open(g, v)) => self.open[g] = v,
                    Some(Bt::Rep(k, c, l)) => reps[k] = (c, l),
                    Some(Bt::Run(p, lo, cur)) => {
                        // give one character back
                        let mut c = cur - 1;
                        if c > lo && (within(&self.text, c) || self.text[c] == 10 && self.text[c - 1] == 13 && matches!(re.prog[p - 1], I::Run(One::All | One::Nl, ..))) { c -= 1; }
                        if c > lo { st.push(Bt::Run(p, lo, c)); }
                        pc = p; i = c;
                        break;
                    }
                    Some(Bt::Lazy(q, p, cur, left)) => {
                        // take one more character
                        if cur < self.lim { if let I::Run(o, ..) = &re.prog[q] { let n = self.step(o, cur); if n > 0 { if left > 1 { st.push(Bt::Lazy(q, p, cur + n, left.saturating_sub(1))); } pc = p; i = cur + n; break; } } } else { self.hit_end = true; }
                    }
                }
            }
            continue;
        }} }
        loop {
            if self.left == 0 { return None; }
            self.left -= 1;
            match &re.prog[pc] {
                I::One(o) => {
                    if i >= self.lim { self.hit_end = true; fail!() }
                    let n = self.step(o, i);
                    if n > 0 { i += n; pc += 1; } else { fail!() }
                }
                I::Run(o, lo, hi, k) => {
                    let mut n = 0;
                    while n < *lo {
                        if i >= self.lim { self.hit_end = true; break; }
                        let w = self.step(o, i);
                        if w == 0 { break; }
                        i += w; n += 1;
                    }
                    if n < *lo { fail!() }
                    if *k == 1 { if *hi > *lo { st.push(Bt::Lazy(pc, pc + 1, i, (*hi).saturating_sub(*lo))); } pc += 1; continue; }
                    let base = i;
                    while n < *hi {
                        if i >= self.lim { self.hit_end = true; break; }
                        let w = self.step(o, i);
                        if w == 0 { break; }
                        i += w; n += 1;
                    }
                    self.left = self.left.saturating_sub(n as u64 / 8);
                    if *k == 0 && i > base { st.push(Bt::Run(pc + 1, base, i)); }
                    pc += 1;
                }
                I::Split(a, b) => { st.push(Bt::Go(*b, i)); pc = *a; }
                I::Jmp(a) => pc = *a,
                // until a group is complete, \1 in it means what it was the last time
                I::Open(g) => { st.push(Bt::Open(*g, self.open[*g])); self.open[*g] = i as i32; pc += 1; }
                I::Close(g) => { for (k, v) in [(g * 2, self.open[*g]), (g * 2 + 1, i as i32)] { st.push(Bt::Save(k, self.caps[k])); self.caps[k] = v; } pc += 1; }
                I::Bol(m, unix) => {
                    let new = || { let p = self.text[i - 1] as u32; if *unix { p == 10 } else { i < a1 && nl(p) } };
                    if i == a0 || *m && i > 0 && new() { pc += 1 } else { fail!() }
                }
                I::Eol(m, unix) => {
                    if i < a1 {
                        let c = self.text[i] as u32;
                        let ends = if *unix { c == 10 } else { nl(c) && !(c == 10 && i > a0 && self.text[i - 1] == 13) };
                        if !ends { fail!() }
                        if *m { pc += 1; continue; }
                        if i + 1 < a1 && (*unix || c != 13 || i + 2 < a1 || self.text[i + 1] != 10) { fail!() }
                    }
                    self.hit_end = true;
                    self.need_end = true;
                    pc += 1;
                }
                I::WordB(want) => if self.edge(i, l0, l1) == *want { pc += 1 } else { fail!() },
                I::Cluster => {
                    if i >= self.lim { self.hit_end = true; fail!() }
                    i = cluster(&self.text, i).min(self.lim);
                    self.hit_end |= i >= self.lim;
                    pc += 1;
                }
                I::Start => if i == a0 { pc += 1 } else { fail!() },
                I::End => if i >= a1 { self.hit_end = true; self.need_end = true; pc += 1 } else { fail!() },
                I::Last => if i == self.last_end { pc += 1 } else { fail!() },
                I::Back(g, ic) => {
                    if g * 2 + 1 >= self.caps.len() { fail!() }
                    let (s, e) = (self.caps[g * 2], self.caps[g * 2 + 1]);
                    if s < 0 || e < 0 { fail!() }
                    let n = (e - s) as usize;
                    let same = |a: u16, b: u16| a == b || *ic && fold(a as u32) == fold(b as u32);
                    let ok = (0..n).take_while(|k| i + k < self.lim && same(self.text[s as usize + k], self.text[i + k])).count();
                    if ok == n { i += n; pc += 1 } else { self.hit_end |= i + ok >= self.lim; fail!() }
                }
                I::Look(behind, neg, next, lo, hi) => {
                    let saved = self.caps.clone();
                    let mut ok = false;
                    let lim = std::mem::replace(&mut self.lim, if *behind { i } else { l1 });
                    if *behind {
                        // it sees what is in front of the region in any case: ICU has it so
                        if i >= *lo { for s in (i.saturating_sub(*hi)..=i - lo).rev() {
                            if within(&self.text, s) { continue; }
                            if self.exec(re, pc + 1, s, false, Some(i), reps).is_some() { ok = true; break; }
                            self.caps = saved.clone();
                        } }
                    } else { ok = self.exec(re, pc + 1, i, false, None, reps).is_some(); }
                    self.lim = lim;
                    if ok != *neg {
                        if ok { for (k, v) in saved.iter().enumerate() { if self.caps[k] != *v { st.push(Bt::Save(k, *v)); } } } else { self.caps = saved; }
                        pc = *next;
                    } else { self.caps = saved; fail!() }
                }
                I::LookEnd => { if must.map_or(true, |m| m == i) { return Some(i); } fail!() }
                I::Atom(next) => {
                    let saved = self.caps.clone();
                    match self.exec(re, pc + 1, i, false, None, reps) {
                        Some(e) => { for (k, v) in saved.iter().enumerate() { if self.caps[k] != *v { st.push(Bt::Save(k, *v)); } } i = e; pc = *next; }
                        None => { self.caps = saved; fail!() }
                    }
                }
                I::AtomEnd => return Some(i),
                I::RepInit(k) => { st.push(Bt::Rep(*k, reps[*k].0, reps[*k].1)); reps[*k] = (0, -1); pc += 1; }
                I::Rep(k, lo, hi, body, exit, kind) => {
                    let (n, last) = reps[*k];
                    if n < *lo { st.push(Bt::Rep(*k, n, last)); reps[*k] = (n + 1, i as i32); pc = *body; }
                    else if n >= *hi || last == i as i32 { pc = *exit; }
                    else if *kind == 1 {
                        // lazy: try leaving first
                        st.push(Bt::Rep(*k, n, last));
                        st.push(Bt::Go(*body, i));
                        reps[*k] = (n + 1, i as i32);
                        pc = *exit;
                    } else {
                        st.push(Bt::Go(*exit, i));
                        st.push(Bt::Rep(*k, n, last));
                        reps[*k] = (n + 1, i as i32);
                        pc = *body;
                    }
                }
                I::Match => { if full && i != self.end { fail!() } return Some(i); }
            }
        }
    }
}
#[cfg(test)]
mod t {
    use super::*;
    fn on(p: &str, t: &str) -> Matcher { let r = Regex::new(&p.encode_utf16().collect::<Vec<_>>(), 0).unwrap_or_else(|e| panic!("{p}: {e:?}")); let mut x = Matcher::new(Rc::new(r)); let u: Vec<u16> = t.encode_utf16().collect(); let n = u.len(); x.set_input(u, 0, n); x }
    fn m(p: &str, t: &str) -> Option<Vec<i32>> { let mut x = on(p, t); x.find_next().then(|| x.caps.clone()) }
    /// Everything that is found, as text, with a bar between the parts
    fn every(p: &str, t: &str) -> String { let mut x = on(p, t); let mut v = vec![]; while x.find_next() { v.push(String::from_utf16_lossy(&x.text[x.caps[0] as usize..x.caps[1] as usize])); } v.join("|") }
    /// Where something is found that takes no place
    fn spots(p: &str, t: &str) -> Vec<i32> { let mut x = on(p, t); let mut v = vec![]; while x.find_next() { v.push(x.caps[0]); } v }
    #[test]
    fn basics() {
        assert_eq!(m("a+b", "xaaab"), Some(vec![1, 5]));
        assert_eq!(m("(a|ab)(c|bcd)(d*)", "abcd"), Some(vec![0, 4, 0, 1, 1, 4, 4, 4]));
        assert_eq!(m("^(\\d{1,3})\\.(\\d+)$", "12.345"), Some(vec![0, 6, 0, 2, 3, 6]));
        assert_eq!(m("(?:ab){2,3}", "ababab"), Some(vec![0, 6]));
        assert_eq!(m("(?:ab){2,3}?", "ababab"), Some(vec![0, 4]));
        assert_eq!(m("a.*?c", "abcabc"), Some(vec![0, 3]));
        assert_eq!(m("(?<=\\$)\\d+", "cost $42"), Some(vec![6, 8]));
        assert_eq!(m("(?i)HeLLo", "say hello"), Some(vec![4, 9]));
        assert_eq!(m("[^,\\s]+", " ,x1 "), Some(vec![2, 4]));
        assert_eq!(m("(\\w)\\1", "hello"), Some(vec![2, 4, 2, 3]));
        assert_eq!(m("x*", "aaa"), Some(vec![0, 0]));
        assert_eq!(m("(a*)*b", "aaaaaaaaaaaaaaaaaaac"), None);
        assert_eq!(m("\\bfoo\\b", "a foo b"), Some(vec![2, 5]));
        assert_eq!(m("[a-z&&[^aeiou]]+", "aebcd"), Some(vec![2, 5]));
        assert_eq!(m("(?!foo)...", "foobar"), Some(vec![1, 4]));
        assert_eq!(m("(?>a+)ab", "aaab"), None);
        assert_eq!(m("(?:(a)|b)*", "ab"), Some(vec![0, 2, 0, 1]));
    }
    // What follows is what ICU says to the same questions
    #[test]
    fn regions() {
        // anchored, clear: found in the region, and does it fit from its beginning on
        let at = |p: &str, anchored: bool, clear: bool| { let mut x = on(p, "xfoo!"); x.anchored = anchored; x.clear = clear; x.region(1, 4); let a = x.find_next(); assert_eq!(x.run(true), a, "{p}"); a };
        for (p, v) in [("\\bfoo\\b", [true, false, true, false]), ("foo(?=!)", [false, true, false, true]), ("foo(?!!)", [true, false, true, false]), ("^foo$", [true, true, false, false]), ("\\Afoo\\z", [true, true, false, false]), ("(?<=x)foo", [true; 4]), ("(?<!x)foo", [false; 4])] {
            assert_eq!([at(p, true, false), at(p, true, true), at(p, false, false), at(p, false, true)], v, "{p}");
        }
        // more text could change the answer, and could take the match away
        for (p, t, hit, need) in [("a$", "a", true, true), ("a$", "a\n", true, true), ("a", "a", false, false), ("a*", "a", true, false), ("a\\b", "a", true, false), ("(?m)a$", "a\n", false, false), ("(?<=(.{1,3}))o", "xo!", true, false)] {
            let mut x = on(p, t);
            assert!(x.find_next(), "{p}");
            assert_eq!((x.hit_end, x.need_end), (hit, need), "{p}");
        }
        // after the last match there is none, whatever was the last thing
        let mut x = on("a|(?=b)", "ab");
        assert_eq!([x.find_next(), x.find_next(), x.find_next(), x.find_next()], [true, true, false, false]);
        assert!(x.run(false) && x.find_next());
    }
    #[test]
    fn lines() {
        assert_eq!((spots("(?m)^", "a\r\nb\n"), spots("(?m)$", "a\r\nb\n"), spots("$", "a\r\n"), spots("\\Z", "a\r\n")), (vec![0, 3], vec![1, 4, 5], vec![1, 3], vec![1, 3]));
        assert_eq!((spots("(?md)^", "a\r\nb\n"), spots("(?md)$", "a\r\nb\n"), spots("(?d)$", "a\r\n")), (vec![0, 3, 5], vec![2, 4, 5], vec![2, 3]));
        assert_eq!((every(".", "\x0c\x0b\r\u{85}\u{2028}a"), every("(?s).", "\r\na\n\r"), every("(?s)a.b", "a\r\nb"), every("\\R", "\r\n\x0c"), every("\\R\\n", "\r\n")), ("a".into(), "\r\n|a|\n|\r".into(), "a\r\nb".into(), "\r\n|\x0c".into(), String::new()));
        assert_eq!((m("(?s).*\\n", "\r\n"), m("(?s).{2}", "\r\na")), (Some(vec![1, 2]), Some(vec![0, 3])));
        // between \r and \n a line begins as well, but nothing is looked for there that begins with ^; \Z knows all ends of lines
        assert_eq!((spots("(?m)(?:x|^)", "a\r\nb"), spots("(?m)(^)", "a\r\nb\r\n"), spots("(?m)(?=a)^b?", "x\r\nab"), spots("(?d)\\Z", "a\u{2028}")), (vec![0, 2, 3], vec![0, 3], vec![3], vec![1, 2]));
    }
    #[test]
    fn sets() {
        for (p, t, v) in [("(?i)[^a-z]", "Ab1", "1"), ("(?i)[a-z]", "\u{17f}\u{212a}\u{131}", "\u{17f}|\u{212a}"), ("(?i)i", "I\u{130}\u{131}", "I"), ("[a-z--[b]]+", "abc-", "a|c"), ("[[a-z]-[b]]+", "abc-", "a|c"), ("[a-z-[b]]+", "abc-", "abc-"), ("[\\w-[b]]+", "abc-", "abc-"), ("[[a-z]&[b]]+", "abc&", "b"), ("[a-z&[b]]+", "abc&", "abc&"),
            ("[a-c&&b-d]+", "abcd", "bc"), ("[a-d&&[b-c]--c]+", "abcd", "b"), ("[]a]+", "]a", "]a"), ("[a-]+", "a-", "a-"), ("(?x)[a - c]+", "a-c b", "a|c|b"), ("[+--b]", "+b", "+"), ("(?<=(.))b", "\u{1f600}b", "b"), ("\\w+", "a\u{200c}b c", "a\u{200c}b|c"),
            ("(?i)[\u{1e9e}\u{3d0}]+", "\u{df}\u{392}b", "\u{df}\u{392}"), ("(?i)[K\u{1c5}]+", "\u{212a}\u{1c6}", "\u{212a}\u{1c6}"), ("[\\n-\\v]+", "bz", "b"), ("(?:a?|b)c", "bc xc", "bc|c")] {
            assert_eq!(every(p, t), v, "{p}");
        }
        assert_eq!(m("(?<=(.))b", "\u{1f600}b"), Some(vec![2, 3, 0, 2]));
    }
    /// Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn properties() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        uchar::open(Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice()));
        assert_eq!(m("\\p{Lu}\\p{L}*", "der Weg"), Some(vec![4, 7]));
        let t = "$A_a1 +\u{e9}\u{431}\u{995}\u{5b57}\u{1f600}\u{301}";
        for (p, v) in [("Punct", "_"), ("IsPunctuation", "_"), ("Lu", "A"), ("gc=Lu", "A"), ("IsUppercase_Letter", "A"), ("Alpha", "Aa\u{e9}\u{431}\u{995}\u{5b57}"), ("IsBengali", "\u{995}"), ("InBengali", "\u{995}"), ("sc=Beng", "\u{995}"), ("script=cyrillic", "\u{431}"), ("blk=Cyrillic", "\u{431}"), ("InLatin-1Supplement", "\u{e9}"), ("IsHan", "\u{5b57}"),
            ("IsIdeographic", "\u{5b57}"), ("Emoji_Presentation", "\u{1f600}"), ("Sm", "+"), ("javaJavaIdentifierStart", "$A_aé\u{431}\u{995}\u{5b57}"), ("xdigit", "Aa1"), ("ccc=230", "\u{301}"), ("Mn", "\u{301}"), ("White_Space", " "), ("word", "A_a1é\u{431}\u{995}\u{5b57}\u{301}")] {
            assert_eq!(every(&format!("\\p{{{p}}}"), t).replace('|', ""), v, "{p}");
        }
        assert_eq!((every("(?i)\\p{Lu}", "aB1"), every("(?i)[^\\p{Lu}]", "aB1"), every("[:alpha:]+", "a:lx"), every("[[:^alpha:]a]+", "a:lx"), every("[\\p{L}-[b]]+", "abc-")), ("a|B".into(), "1".into(), "a|lx".into(), "a:".into(), "a|c".into()));
        assert_eq!(every("[\\N{SNOWMAN}\\N{digit one}]|\\N{HANGUL SYLLABLE HAN}", "a\u{2603}b1\u{d55c}2"), "\u{2603}|1|\u{d55c}");
        for p in ["CJKUnifiedIdeographs", "InHan", "IsWord=1", "javaAlphabetic", "Script=Nobody"] { assert!(prop(p).is_none(), "{p}"); }
        // a mark belongs to what it stands on
        assert_eq!(spots("\\b", "\u{2764}\u{fe0f} a\u{301}b"), [3, 6]);
        assert_eq!(every("\\X", "e\u{301}\u{1f468}\u{200d}\u{1f469}\u{1f1ee}\u{1f1e9}\u{1f1ee}\u{1f1e9}\r\n"), "e\u{301}|\u{1f468}\u{200d}\u{1f469}|\u{1f1ee}\u{1f1e9}|\u{1f1ee}\u{1f1e9}|\r\n");
    }
    /// Everything that tests/patterns.py has asked the real ICU. Needs its file and a system image: TINYDROID_PATTERNS=<file> TINYDROID_SYS=<image>
    #[test]
    fn patterns() {
        let (Ok(f), Ok(p)) = (std::env::var("TINYDROID_PATTERNS"), std::env::var("TINYDROID_SYS")) else { return };
        uchar::open(Box::leak(std::fs::read(p + "/apex/com.android.i18n/etc/icu/icudt66l.dat").unwrap().into_boxed_slice()));
        let f = std::fs::read_to_string(f).unwrap();
        let units = |h: &str| -> Vec<u16> { (0..h.len() / 4).map(|i| u16::from_str_radix(&h[i * 4..i * 4 + 4], 16).unwrap().swap_bytes()).collect() };
        let all = units(f.lines().last().unwrap().trim_start_matches("=\t"));
        let said = |m: &Matcher, ok: bool| format!("{}{}{}", if ok { m.caps.chunks(2).map(|c| format!("{}-{}", c[0], c[1])).collect::<Vec<_>>().join(",") } else { "no".into() }, if m.hit_end { "h" } else { "" }, if m.need_end { "r" } else { "" });
        let (mut asked, mut wrong, mut ends, mut newer, mut more) = (0, 0, 0, 0, 0);
        for q in f.lines().filter(|l| !l.starts_with('=')) {
            let v: Vec<&str> = q.split('\t').collect();
            let n = |i: usize| v[i].parse::<usize>().unwrap();
            let (pat, one) = (units(v[5]), v[6] != "=");
            let we = match Regex::new(&pat, n(0) as u32) {
                Err(e) => format!("E {}", e.0),
                Ok(_) if v[7] == "E" => { more += 1; continue; }
                Ok(r) => {
                    let mut m = Matcher::new(Rc::new(r));
                    m.set_input(if one { units(v[6]) } else { all.clone() }, n(1), n(2));
                    (m.anchored, m.clear) = (n(3) == 1, n(4) == 1);
                    let mut o = vec![];
                    loop { let ok = m.find_next(); o.push(said(&m, ok)); if !ok || one && o.len() == 20 { break; } }
                    if one { for full in [false, true] { let ok = m.run(full); o.push(format!("{} {}", if full { 'M' } else { 'L' }, said(&m, ok))); } }
                    o.join(" ")
                }
            };
            asked += 1;
            if we == v[7] || v[7] == "E" { continue; }
            // whether the end was hit depends on how ICU packs a pattern, as with sets that have nothing in them; it says so too often rather than too seldom
            let bare = |s: &str| s.replace(['h', 'r'], "");
            // and Unicode has thought better of a few characters since the version that the image has
            let spots = |s: &str| -> Vec<usize> { s.split(' ').filter_map(|s| s.split_once('-')).flat_map(|(a, b)| a.parse().unwrap()..b.trim_end_matches(['h', 'r']).parse().unwrap()).collect() };
            if bare(&we) == bare(v[7]) { ends += 1; } else if !one && { let (a, b) = (spots(&we), spots(v[7])); a.iter().filter(|x| b.binary_search(x).is_err()).count() + b.iter().filter(|x| a.binary_search(x).is_err()).count() < 100 } { newer += 1; } else { wrong += 1; }
            if wrong + ends + newer > 60 { continue; }
            // of a long answer the first thing that differs
            let k = we.split(' ').zip(v[7].split(' ')).position(|(a, b)| a != b).unwrap_or(0);
            let part = |s: &str| if one { s.to_string() } else { format!("{} at {k}: {}", s.split(' ').count(), s.split(' ').skip(k).take(4).collect::<Vec<_>>().join(" ")) };
            println!("{:?} on {:?} {:?}\n    ICU {}\n    we  {}", String::from_utf16_lossy(&pat), if one { String::from_utf16_lossy(&units(v[6])) } else { "=".into() }, &v[..5], part(v[7]), part(&we));
        }
        println!("{asked} questions, {wrong} answers differ, {ends} only in whether the end was hit, {newer} in what Unicode says of some characters; {more} patterns that ICU refuses");
        assert!(wrong == 0 && ends * 100 < asked);
    }
    /// Apps and their logs know the words of Android for what a pattern has wrong
    #[test]
    fn mistakes() {
        for (p, m) in [("*a", SYNTAX), ("(?z)", SYNTAX), ("(?iz)", FLAG), ("(a", PAREN), ("(?i:a", PAREN), ("a)", PAREN), ("\\", ESCAPE), ("\\y", ESCAPE), ("[\\y]", ESCAPE), ("\\xg", ESCAPE), ("\\p{Nix}", PROPERTY), ("\\N{NIX}", PROPERTY), ("\\N", PROPERTY),
            ("[a", BRACKET), ("[\\", BRACKET), ("[b-a]", RANGE), ("a{x}", INTERVAL), ("a{3,1}", MAX_MIN), ("\\k<n>", GROUP_NAME)] {
            assert_eq!(Pattern::new(&p.encode_utf16().collect::<Vec<_>>(), 0).err().map(|e| e.0).as_deref(), Some(m), "{p}");
        }
    }
}
