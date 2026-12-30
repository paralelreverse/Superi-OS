// Some texts follow Expat (MIT), see NOTICE
//! What libexpat does for org.apache.harmony.xml: SAX, one event at a time. A document comes in pieces of any
//! size; whatever is complete becomes an event as soon as the one before it has been taken in by Java.
use super::lang::err;
use crate::heap::*;
use crate::vm::*;
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Default)]
struct Attr { uri: String, local: String, q: String, val: String }
enum Ev {
    Start(String, String, String, Vec<Attr>), End(String, String, String), Text(String), Comment(String), Cdata(bool), Ns(String, String), NsEnd(String),
    Dtd(String, Option<String>, Option<String>), DtdEnd, Pi(String, String), Notation(String, Option<String>, Option<String>), Unparsed(String, Option<String>, Option<String>, String), Ext(String, Option<String>, Option<String>),
}
#[derive(Clone)]
enum Ent { Text(String), Ext(Option<String>, Option<String>) }
#[derive(Clone, Copy, PartialEq)]
enum Enc { Utf8, Latin1, Utf16(bool), Unknown16 }
struct Sax {
    ns: bool, enc: Enc, /* bytes of a character that is not complete */ odd: Vec<u8>, b: Vec<u8>, i: usize, last: bool, line: u32, col: u32, begun: bool,
    open: Vec<(String, String, String, usize)>, scope: Vec<(String, String)>, rooted: bool, fragment: bool, ents: BTreeMap<String, Ent>, q: VecDeque<Ev>, attrs: Vec<Attr>, bad: bool,
}
type R<T> = Result<T, &'static str>;
const INVALID: &str = "not well-formed (invalid token)";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
fn blank(c: u8) -> bool { matches!(c, b' ' | b'\t' | b'\n' | b'\r') }
fn find(b: &[u8], p: &[u8]) -> Option<usize> { b.windows(p.len()).position(|w| w == p) }
fn text(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }
/// Lines end with one character, however they end in the document.
fn lines(s: String) -> String { if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s } }
fn name_at(b: &[u8], i: &mut usize) -> R<String> {
    let s = *i;
    while *i < b.len() && (b[*i].is_ascii_alphanumeric() || matches!(b[*i], b'_' | b':' | b'-' | b'.') || b[*i] >= 0x80) { *i += 1; }
    if s == *i || matches!(b[s], b'-' | b'.' | b'0'..=b'9') { Err(INVALID) } else { Ok(text(&b[s..*i])) }
}
fn skip(b: &[u8], i: &mut usize) { while *i < b.len() && blank(b[*i]) { *i += 1; } }
fn quoted(b: &[u8], i: &mut usize) -> R<String> {
    skip(b, i);
    let q = *b.get(*i).ok_or(INVALID)?;
    if q != b'"' && q != b'\'' { return Err(INVALID); }
    let s = *i + 1;
    let n = b[s..].iter().position(|c| *c == q).ok_or(INVALID)?;
    *i = s + n + 1;
    Ok(text(&b[s..s + n]))
}
impl Sax {
    fn new(enc: &str, ns: bool) -> Sax {
        let enc = match enc.to_ascii_uppercase().as_str() { "ISO-8859-1" | "LATIN1" | "US-ASCII" | "WINDOWS-1252" => Enc::Latin1, "UTF-16" => Enc::Unknown16, "UTF-16LE" => Enc::Utf16(false), "UTF-16BE" => Enc::Utf16(true), _ => Enc::Utf8 };
        Sax { ns, enc, odd: vec![], b: vec![], i: 0, last: false, line: 1, col: 0, begun: false, open: vec![], scope: vec![], rooted: false, fragment: false, ents: BTreeMap::new(), q: VecDeque::new(), attrs: vec![], bad: false }
    }
    fn feed(&mut self, d: &[u8]) {
        if self.i > 0 { self.b.drain(..self.i); self.i = 0; }
        if !self.begun && !d.is_empty() {
            // the first bytes can say more than the caller
            self.begun = true;
            if d.starts_with(&[0xff, 0xfe]) { self.enc = Enc::Utf16(false); } else if d.starts_with(&[0xfe, 0xff]) { self.enc = Enc::Utf16(true); } else if self.enc == Enc::Unknown16 { self.enc = Enc::Utf16(d[0] == 0); }
        }
        match self.enc {
            Enc::Latin1 => for &c in d { let mut t = [0; 4]; self.b.extend_from_slice((c as char).encode_utf8(&mut t).as_bytes()); },
            Enc::Utf16(big) => {
                self.odd.extend_from_slice(d);
                let u: Vec<u16> = self.odd.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
                // half of a pair waits for the other one
                let n = if u.last().map_or(false, |c| (0xd800..0xdc00).contains(c)) { u.len() - 1 } else { u.len() };
                self.odd.drain(..n * 2);
                self.units(&u[..n]);
            }
            _ => self.b.extend_from_slice(d),
        }
    }
    fn units(&mut self, u: &[u16]) { for c in char::decode_utf16(u.iter().copied()) { let mut t = [0; 4]; let c = c.unwrap_or('\u{fffd}'); if c != '\u{feff}' { self.b.extend_from_slice(c.encode_utf8(&mut t).as_bytes()); } } }
    fn pass(&mut self, n: usize) { for &c in &self.b[self.i..self.i + n] { if c == b'\n' { self.line += 1; self.col = 0; } else if c & 0xc0 != 0x80 { self.col += 1; } } self.i += n; }
    /// Entities in a piece of text; `at`: attributes do not keep line ends apart from blanks.
    fn expand(&mut self, s: &str, at: bool, deep: u32) -> R<String> {
        if deep > 8 { return Err("recursive entity reference"); }
        let mut o = String::with_capacity(s.len());
        let mut r = s;
        while let Some(k) = r.find('&') {
            o.push_str(&r[..k]);
            let e = r[k..].find(';').ok_or(INVALID)? + k;
            let n = &r[k + 1..e];
            r = &r[e + 1..];
            match n {
                "lt" => o.push('<'), "gt" => o.push('>'), "amp" => o.push('&'), "quot" => o.push('"'), "apos" => o.push('\''),
                _ if n.starts_with('#') => { let v = if let Some(h) = n[1..].strip_prefix('x') { u32::from_str_radix(h, 16) } else { n[1..].parse() }; o.push(v.ok().and_then(char::from_u32).ok_or("reference to invalid character number")?); }
                _ => match self.ents.get(n).cloned() {
                    Some(Ent::Text(t)) => { if o.len() + t.len() > 1 << 20 { return Err("limit on input amplification factor (from DTD and entities) breached"); } let t = self.expand(&t, at, deep + 1)?; o.push_str(&t); }
                    Some(Ent::Ext(p, y)) if !at => { let t = std::mem::take(&mut o); self.say(t); self.q.push_back(Ev::Ext(n.into(), p, y)); }
                    Some(_) => return Err("reference to external entity in attribute"),
                    None => return Err("undefined entity"),
                },
            }
        }
        o.push_str(r);
        Ok(if at { o.replace(['\t', '\n'], " ") } else { o })
    }
    fn say(&mut self, t: String) { if !t.is_empty() { self.q.push_back(Ev::Text(t)); } }
    /// uri, local name of a name with or without a prefix
    fn bind(&self, q: &str, attr: bool) -> R<(String, String)> {
        if !self.ns { return Ok((String::new(), String::new())); }
        let (p, l) = q.split_once(':').unwrap_or(("", q));
        if p.is_empty() && attr { return Ok((String::new(), q.into())); }
        if p == "xml" { return Ok((XML_NS.into(), l.into())); }
        match self.scope.iter().rev().find(|x| x.0 == p) { Some(x) => Ok((x.1.clone(), l.into())), None if p.is_empty() => Ok((String::new(), q.into())), None => Err("unbound prefix") }
    }
    fn start(&mut self, t: &[u8]) -> R<()> {
        let (t, empty) = if t.last() == Some(&b'/') { (&t[..t.len() - 1], true) } else { (t, false) };
        let mut i = 0;
        let q = name_at(t, &mut i)?;
        if self.open.is_empty() { if self.rooted && !self.fragment { return Err("junk after document element"); } self.rooted = true; }
        let mark = self.scope.len();
        let mut raw = vec![];
        loop {
            let s = i;
            skip(t, &mut i);
            if i >= t.len() { break; }
            if s == i { return Err(INVALID); }
            let n = name_at(t, &mut i)?;
            skip(t, &mut i);
            if t.get(i) != Some(&b'=') { return Err(INVALID); }
            i += 1;
            let v = lines(quoted(t, &mut i)?);
            if v.contains('<') { return Err(INVALID); }
            let v = self.expand(&v, true, 0)?;
            if raw.iter().any(|x: &(String, String)| x.0 == n) { return Err("duplicate attribute"); }
            if self.ns && (n == "xmlns" || n.starts_with("xmlns:")) { let p = n.get(6..).unwrap_or("").to_string(); self.scope.push((p.clone(), v.clone())); self.q.push_back(Ev::Ns(p, v)); } else { raw.push((n, v)); }
        }
        let mut a = Vec::with_capacity(raw.len());
        for (n, v) in raw { let (uri, local) = self.bind(&n, true)?; a.push(Attr { uri, local, q: n, val: v }); }
        let (u, l) = self.bind(&q, false)?;
        self.q.push_back(Ev::Start(u.clone(), l.clone(), q.clone(), a));
        self.open.push((u, l, q, mark));
        if empty { self.end(None)?; }
        Ok(())
    }
    fn end(&mut self, n: Option<&str>) -> R<()> {
        let (u, l, q, mark) = self.open.pop().ok_or(INVALID)?;
        if n.map_or(false, |n| n != q) { return Err("mismatched tag"); }
        self.q.push_back(Ev::End(u, l, q));
        while self.scope.len() > mark { let (p, _) = self.scope.pop().unwrap(); self.q.push_back(Ev::NsEnd(p)); }
        Ok(())
    }
    /// SYSTEM "..." or PUBLIC "..." "..."
    fn ids(t: &[u8], i: &mut usize) -> R<(Option<String>, Option<String>)> {
        skip(t, i);
        if t[*i..].starts_with(b"SYSTEM") { *i += 6; return Ok((None, Some(quoted(t, i)?))); }
        if t[*i..].starts_with(b"PUBLIC") { *i += 6; let p = quoted(t, i)?; let k = *i; return Ok(match quoted(t, i) { Ok(s) => (Some(p), Some(s)), Err(_) => { *i = k; (Some(p), None) } }); }
        Ok((None, None))
    }
    fn doctype(&mut self, t: &[u8]) -> R<()> {
        let mut i = 0;
        skip(t, &mut i);
        let n = name_at(t, &mut i)?;
        let (p, s) = Self::ids(t, &mut i)?;
        self.q.push_back(Ev::Dtd(n, p, s));
        skip(t, &mut i);
        if t.get(i) == Some(&b'[') {
            i += 1;
            loop {
                skip(t, &mut i);
                let r = &t[i.min(t.len())..];
                if r.is_empty() { return Err(INVALID); }
                if r[0] == b']' { break; }
                if r[0] == b'%' { i += r.iter().position(|c| *c == b';').ok_or(INVALID)? + 1; continue; }
                if r.starts_with(b"<!--") { let e = find(&r[4..], b"-->").ok_or(INVALID)? + 4; self.q.push_back(Ev::Comment(lines(text(&r[4..e])))); i += e + 3; continue; }
                if r.starts_with(b"<?") { let e = find(&r[2..], b"?>").ok_or(INVALID)? + 2; self.pi(&r[2..e])?; i += e + 2; continue; }
                let e = tag_end(r).ok_or(INVALID)?;
                let d = &r[..e];
                i += e + 1;
                if let Some(d) = d.strip_prefix(b"<!ENTITY") {
                    let mut k = 0;
                    skip(d, &mut k);
                    if d.get(k) == Some(&b'%') { continue; }
                    let n = name_at(d, &mut k)?;
                    let (p, s) = Self::ids(d, &mut k)?;
                    if p.is_none() && s.is_none() { let v = quoted(d, &mut k)?; self.ents.entry(n).or_insert(Ent::Text(v)); continue; }
                    skip(d, &mut k);
                    if d[k.min(d.len())..].starts_with(b"NDATA") { k += 5; skip(d, &mut k); let w = name_at(d, &mut k)?; self.q.push_back(Ev::Unparsed(n, p, s, w)); } else { self.ents.entry(n).or_insert(Ent::Ext(p, s)); }
                } else if let Some(d) = d.strip_prefix(b"<!NOTATION") { let mut k = 0; skip(d, &mut k); let n = name_at(d, &mut k)?; let (p, s) = Self::ids(d, &mut k)?; self.q.push_back(Ev::Notation(n, p, s)); } else if !d.starts_with(b"<!") { return Err("syntax error"); }
            }
        }
        self.q.push_back(Ev::DtdEnd);
        Ok(())
    }
    fn pi(&mut self, t: &[u8]) -> R<()> {
        let mut i = 0;
        let n = name_at(t, &mut i)?;
        skip(t, &mut i);
        // the declaration at the top is none
        if n.eq_ignore_ascii_case("xml") { return Ok(()); }
        self.q.push_back(Ev::Pi(n, lines(text(&t[i..]))));
        Ok(())
    }
    /// The next event, None if the rest of it has not come yet.
    fn next(&mut self) -> R<Option<Ev>> {
        loop {
            if let Some(e) = self.q.pop_front() { return Ok(Some(e)); }
            if self.bad { return Ok(None); }
            if self.line == 1 && self.col == 0 && self.b[self.i..].starts_with(b"\xef\xbb\xbf") { self.i += 3; }
            let r = &self.b[self.i..];
            if r.is_empty() { if self.last && !self.fragment { if !self.rooted { return Err("no element found"); } if !self.open.is_empty() { return Err("no element found"); } } return Ok(None); }
            if r[0] != b'<' {
                let e = r.iter().position(|c| *c == b'<');
                let mut n = e.unwrap_or(r.len());
                if e.is_none() && !self.last {
                    // an entity, a line end or a character may go on in the next piece
                    if let Some(k) = r.iter().rposition(|c| *c == b'&') { if !r[k..].contains(&b';') && n - k < 64 { n = k; } }
                    if n > 0 && r[n - 1] == b'\r' { n -= 1; }
                    let mut k = n;
                    while k > 0 && n - k < 3 && r[k - 1] & 0xc0 == 0x80 { k -= 1; }
                    if k > 0 && r[k - 1] >= 0xc0 && n - k + 1 < match r[k - 1] { 0xc0..=0xdf => 2, 0xe0..=0xef => 3, _ => 4 } { n = k - 1; }
                    if n == 0 { return Ok(None); }
                }
                let s = lines(text(&r[..n]));
                if self.open.is_empty() && !self.fragment { if s.trim_matches([' ', '\n', '\t']).is_empty() { self.pass(n); continue; } return Err(if self.rooted { "junk after document element" } else { "syntax error" }); }
                let s = self.expand(&s, false, 0)?;
                self.say(s);
                self.pass(n);
                continue;
            }
            // which of them it is may not be known yet
            if !self.last && [&b"<![CDATA["[..], b"<!DOCTYPE", b"<!--"].iter().any(|p| r.len() < p.len() && p.starts_with(r)) { return Ok(None); }
            let (head, tail): (&[u8], &[u8]) = if r.starts_with(b"<?") { (b"<?", b"?>") } else if r.starts_with(b"<!--") { (b"<!--", b"-->") } else if r.starts_with(b"<![CDATA[") { (b"<![CDATA[", b"]]>") } else if r.starts_with(b"<!DOCTYPE") { (b"<!DOCTYPE", b">") } else if r.starts_with(b"</") { (b"</", b">") } else { (b"<", b">") };
            let k = head.len();
            let e = match if head == b"<!DOCTYPE" { doctype_end(r) } else if head == b"<" { tag_end(r) } else { find(&r[k..], tail).map(|e| e + k) } { Some(e) => e, None if self.last => return Err("unclosed token"), None => return Ok(None) };
            let t = r[k..e].to_vec();
            let n = e + tail.len();
            match k {
                2 if head == b"<?" => self.pi(&t)?,
                2 => { let mut i = 0; let n = name_at(&t, &mut i)?; skip(&t, &mut i); if i < t.len() { return Err(INVALID); } self.end(Some(&n))? }
                4 => { if find(&t, b"--").is_some() { return Err(INVALID); } self.q.push_back(Ev::Comment(lines(text(&t)))) }
                9 if tail == b">" => { if self.rooted { return Err("syntax error"); } self.doctype(&t)? }
                9 => { if self.open.is_empty() && !self.fragment { return Err("syntax error"); } self.q.push_back(Ev::Cdata(true)); self.say(lines(text(&t))); self.q.push_back(Ev::Cdata(false)); }
                _ => self.start(&t)?,
            }
            self.pass(n);
        }
    }
}
/// Where a tag ends: '>' inside of quotes does not count.
fn tag_end(r: &[u8]) -> Option<usize> { let mut q = 0; for (i, &c) in r.iter().enumerate() { if q != 0 { if c == q { q = 0; } } else if c == b'"' || c == b'\'' { q = c; } else if c == b'>' { return Some(i); } } None }
fn doctype_end(r: &[u8]) -> Option<usize> {
    let (mut i, mut inside, mut q) = (0, false, 0);
    while i < r.len() {
        let c = r[i];
        if q != 0 { if c == q { q = 0; } }
        else if r[i..].starts_with(b"<!--") { i += find(&r[i..], b"-->")? + 3; continue; }
        else { match c { b'"' | b'\'' => q = c, b'[' => inside = true, b']' => inside = false, b'>' if !inside => return Some(i), _ => {} } }
        i += 1;
    }
    None
}

fn sax(p: u64) -> &'static mut Sax { unsafe { &mut *(p as usize as *mut Sax) } }
fn attrs(p: i64) -> &'static Vec<Attr> { unsafe { &*(p as usize as *const Vec<Attr>) } }
/// Hand over what there is, a call at a time.
fn go(vm: &mut Vm, this: Ref, p: u64) -> NRes {
    let s = sax(p);
    let e = match s.next() { Ok(Some(e)) => e, Ok(None) => return Ok(0), Err(m) => { s.bad = true; return err("Lorg/apache/harmony/xml/ExpatException;", m) } };
    let o = |vm: &mut Vm, x: &Option<String>| x.as_ref().map_or(0, |x| vm.str_new(x));
    let units = |vm: &mut Vm, t: &str| { let u: Vec<u16> = t.encode_utf16().collect(); let a = vm.heap.new_arr(vm.k.c_arr, u.len() as u32); for (i, c) in u.iter().enumerate() { vm.heap.w16(a, 8 + i as u32 * 2, *c); } (a, u.len() as u32) };
    const S1: &str = "(Ljava/lang/String;)V";
    const S2: &str = "(Ljava/lang/String;Ljava/lang/String;)V";
    const S3: &str = "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V";
    let (n, d, a): (&str, &str, Vec<u32>) = match &e {
        Ev::Start(u, l, q, a) => { s.attrs = a.clone(); let at = &s.attrs as *const Vec<Attr> as u64; ("startElement", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JI)V", vec![vm.str_new(u), vm.str_new(l), vm.str_new(q), at as u32, (at >> 32) as u32, a.len() as u32]) }
        Ev::End(u, l, q) => ("endElement", S3, vec![vm.str_new(u), vm.str_new(l), vm.str_new(q)]),
        Ev::Text(t) | Ev::Comment(t) => { let (a, k) = units(vm, t); (if let Ev::Text(_) = e { "text" } else { "comment" }, "([CI)V", vec![a, k]) }
        Ev::Cdata(b) => (if *b { "startCdata" } else { "endCdata" }, "()V", vec![]),
        Ev::Ns(p, u) => ("startNamespace", S2, vec![vm.str_new(p), vm.str_new(u)]),
        Ev::NsEnd(p) => ("endNamespace", S1, vec![vm.str_new(p)]),
        Ev::Dtd(n, p, y) => ("startDtd", S3, vec![vm.str_new(n), o(vm, p), o(vm, y)]),
        Ev::DtdEnd => ("endDtd", "()V", vec![]),
        Ev::Pi(t, d) => ("processingInstruction", S2, vec![vm.str_new(t), vm.str_new(d)]),
        Ev::Notation(n, p, y) => ("notationDecl", S3, vec![vm.str_new(n), o(vm, p), o(vm, y)]),
        Ev::Unparsed(n, p, y, w) => ("unparsedEntityDecl", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V", vec![vm.str_new(n), o(vm, p), o(vm, y), vm.str_new(w)]),
        Ev::Ext(n, p, y) => ("handleExternalEntity", S3, vec![vm.str_new(n), o(vm, p), o(vm, y)]),
    };
    let c = vm.heap.class_of(this);
    let m = vm.method(c, n, d);
    let m = vm.select(c, m);
    let mut v = vec![this];
    v.extend(a);
    Err(Trap::call(m, &v).then(|vm, st, _| go(vm, st[0], st[1] as u64 | (st[2] as u64) << 32), &[this, p as u32, (p >> 32) as u32], 1))
}
pub fn register(n: &mut Nats) {
    n.class("Lorg/apache/harmony/xml/ExpatParser;");
    n.n("staticInitialize", |_, _| Ok(0));
    n.n("initialize", |vm, a| { let e = if a.r(1) == 0 { "UTF-8".into() } else { vm.str_get(a.r(1)) }; Ok(crate::handle(Sax::new(&e, a.z(2)))) });
    n.n("appendBytes", |vm, a| { let d = vm.cut(a.r(3), a.u(4), a.u(5))?; let p = a.j(1) as u64; sax(p).feed(d); go(vm, a.r(0), p) });
    n.n("appendChars", |vm, a| { let u: Vec<u16> = (0..a.u(5)).map(|i| vm.heap.r16(a.r(3), 8 + (a.u(4) + i) * 2)).collect(); let p = a.j(1) as u64; let s = sax(p); s.begun = true; if s.i > 0 { s.b.drain(..s.i); s.i = 0; } s.units(&u); go(vm, a.r(0), p) });
    n.n("appendString", |vm, a| { let u = vm.str_to16(a.r(3)); let p = a.j(1) as u64; let s = sax(p); s.begun |= !u.is_empty(); if s.i > 0 { s.b.drain(..s.i); s.i = 0; } s.units(&u); s.last = a.z(4); go(vm, a.r(0), p) });
    n.n("line(J)I", |_, a| Ok(sax(a.j(0) as u64).line as u64));
    n.n("column(J)I", |_, a| Ok(sax(a.j(0) as u64).col as u64));
    n.n("release", |_, a| { unsafe { drop(Box::from_raw(a.j(1) as usize as *mut Sax)) } Ok(0) });
    n.n("releaseParser", |_, a| { unsafe { drop(Box::from_raw(a.j(0) as usize as *mut Sax)) } Ok(0) });
    // the text of an external entity: elements and text without a root of their own
    n.n("createEntityParser", |_, a| { let p = sax(a.j(0) as u64); let mut s = Sax::new("UTF-8", p.ns); s.fragment = true; s.scope = p.scope.clone(); s.ents = p.ents.clone(); Ok(crate::handle(s)) });
    n.n("cloneAttributes(JI)J", |_, a| Ok(crate::handle(attrs(a.j(0)).clone())));
    n.class("Lorg/apache/harmony/xml/ExpatAttributes;");
    // (parser, attributes, index)
    n.n("getURI(JJI)Ljava/lang/String;", |vm, a| Ok(vm.str_new(&attrs(a.j(2))[a.u(4) as usize].uri) as u64));
    n.n("getLocalName(JJI)Ljava/lang/String;", |vm, a| Ok(vm.str_new(&attrs(a.j(2))[a.u(4) as usize].local) as u64));
    n.n("getQName(JJI)Ljava/lang/String;", |vm, a| Ok(vm.str_new(&attrs(a.j(2))[a.u(4) as usize].q) as u64));
    n.n("getValueByIndex", |vm, a| Ok(vm.str_new(&attrs(a.j(0))[a.u(2) as usize].val) as u64));
    fn by_q(vm: &Vm, a: A) -> Option<usize> { let q = vm.str_get(a.r(2)); attrs(a.j(0)).iter().position(|x| x.q == q) }
    fn by_name(vm: &Vm, a: A) -> Option<usize> { let (u, l) = (vm.str_get(a.r(2)), vm.str_get(a.r(3))); attrs(a.j(0)).iter().position(|x| x.uri == u && x.local == l) }
    n.n("getIndexForQName", |vm, a| Ok(by_q(vm, a).map_or(u32::MAX, |i| i as u32) as u64));
    n.n("getIndex(JLjava/lang/String;Ljava/lang/String;)I", |vm, a| Ok(by_name(vm, a).map_or(u32::MAX, |i| i as u32) as u64));
    n.n("getValueForQName", |vm, a| Ok(by_q(vm, a).map_or(0, |i| vm.str_new(&attrs(a.j(0))[i].val)) as u64));
    n.n("getValue(JLjava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |vm, a| Ok(by_name(vm, a).map_or(0, |i| vm.str_new(&attrs(a.j(0))[i].val)) as u64));
    n.n("freeAttributes", |_, a| { if a.j(1) != 0 { unsafe { drop(Box::from_raw(a.j(1) as usize as *mut Vec<Attr>)) } } Ok(0) });
}
#[cfg(test)]
mod tests {
    use super::*;
    fn run(doc: &[u8], step: usize) -> String {
        let mut s = Sax::new("UTF-8", true);
        let mut o = String::new();
        let mut parts: Vec<&[u8]> = doc.chunks(step).collect();
        parts.push(&[]);
        for (k, p) in parts.iter().enumerate() {
            s.feed(p);
            s.last = k + 1 == parts.len();
            loop {
                match s.next() {
                    Ok(None) => break,
                    Err(e) => { o.push_str(&format!("!{e} {}:{}", s.line, s.col)); return o; }
                    Ok(Some(e)) => match e {
                        Ev::Start(u, l, q, a) => { o.push_str(&format!("<{u}|{l}|{q}")); for x in a { o.push_str(&format!(" {}|{}|{}={}", x.uri, x.local, x.q, x.val)); } o.push('>'); }
                        Ev::End(_, _, q) => o.push_str(&format!("</{q}>")),
                        Ev::Text(t) => o.push_str(&t),
                        Ev::Comment(t) => o.push_str(&format!("({t})")),
                        Ev::Cdata(b) => o.push(if b { '[' } else { ']' }),
                        Ev::Ns(p, u) => o.push_str(&format!("+{p}={u};")),
                        Ev::NsEnd(p) => o.push_str(&format!("-{p};")),
                        Ev::Dtd(n, _, y) => o.push_str(&format!("dtd {n} {y:?};")),
                        Ev::Pi(t, d) => o.push_str(&format!("?{t} {d};")),
                        _ => o.push('.'),
                    },
                }
            }
        }
        o
    }
    #[test]
    fn events() {
        let d = "\u{feff}<?xml version=\"1.0\"?>\r\n<!DOCTYPE a SYSTEM \"x.dtd\" [<!ENTITY me \"aku &lt;\"> <!-- > -->]><a xmlns='u' xmlns:p='v' p:x='1&amp;2' y=\"3\n4\"><b/>é&me; &#x41;<![CDATA[<c>&]]><!--k-->\r\n<p:d>t</p:d></a><?q r s?>";
        let w = "dtd a Some(\"x.dtd\");( > ).+=u;+p=v;<u|a|a v|x|p:x=1&2 |y|y=3 4><u|b|b></b>éaku < A[<c>&](k)\n<v|d|p:d>t</p:d></a>-p;-;?q r s;";
        for n in [1, 2, 3, 7, 1000] { assert_eq!(run(d.as_bytes(), n), w, "in pieces of {n}"); }
        for (d, e) in [("<a><b></a>", "mismatched tag"), ("<a>", "no element found"), ("", "no element found"), ("<a/><b/>", "junk after document element"), ("<a x='1' x='2'/>", "duplicate attribute"), ("<a>&nix;</a>", "undefined entity"), ("<a", "unclosed token"), ("<p:a/>", "unbound prefix"), ("teks", "syntax error")] { let r = run(d.as_bytes(), 1000); assert!(r.contains(&format!("!{e}")), "{d}: {r}"); }
    }
}
