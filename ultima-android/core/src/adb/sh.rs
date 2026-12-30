//! The shell: what `adb shell` talks to. The usual language of sh, without job control.
//! Commands of a pipeline run side by side, as futures.
use super::cmds;
use super::*;
use std::collections::BTreeMap;

// ---- input and output ----
#[derive(Clone)]
pub enum Io {
    Null, Pipe(Rc<Pipe>),
    /// A stream of the shell protocol: number, connection, and whether it goes to a terminal
    Packet(u8, Rc<Pipe>, bool),
    /// plain bytes to a terminal
    Tty(Rc<Pipe>),
    File(Rc<File>, Rc<Cell<u64>>, bool), Text(Rc<RefCell<Vec<u8>>>),
    /// A pipe that an app has the other end of, and the log
    Queue(Rc<exec::End>), Say(i32),
    /// The keys of a terminal that an app has
    Keys(Rc<crate::pty::Pty>),
}
fn crlf(b: &[u8]) -> Vec<u8> { let mut v = Vec::with_capacity(b.len() + 16); let mut p = 0; for &c in b { if c == b'\n' && p != b'\r' { v.push(b'\r'); } v.push(c); p = c; } v }
impl Io {
    /// False if nobody reads it.
    pub async fn write(&self, cx: &Cx, b: &[u8]) -> bool {
        // these never wait for anybody: now and then the device gets a turn, or it stands still for as long as somebody writes
        if matches!(self, Io::Null | Io::File(..)) { cx.lot(b.len()).await; }
        match self {
            Io::Null => true,
            Io::Pipe(p) => p.write(cx, b).await,
            Io::Tty(p) => p.write(cx, &crlf(b)).await,
            Io::Packet(id, p, tty) => {
                for c in b.chunks(16 << 10) {
                    let t;
                    let c = if *tty { t = crlf(c); &t[..] } else { c };
                    cx.until(|| if p.gone.get() || p.q.borrow().len() < ROOM { Some(()) } else { None }).await;
                    if p.gone.get() { return false; }
                    let mut q = p.q.borrow_mut();
                    q.push_back(*id);
                    q.extend((c.len() as u32).to_le_bytes());
                    q.extend(c);
                }
                true
            }
            Io::File(f, at, app) => { let mut b = b; while !b.is_empty() { let p = if *app { f.size() } else { at.get() }; match f.write(p, b) { Ok(n) if n > 0 => { at.set(p + n as u64); b = &b[n..]; } _ => return false } } true }
            Io::Text(t) => { t.borrow_mut().extend_from_slice(b); true }
            Io::Queue(q) => exec::put(cx, q, b).await,
            Io::Keys(_) => false,
            Io::Say(p) => { for l in String::from_utf8_lossy(b).lines() { cx.vm().log(*p, if *p == 4 { "System.out" } else { "System.err" }, l); } true }
        }
    }
    /// Some bytes, nothing at the end.
    pub async fn read(&self, cx: &Cx, n: usize) -> Vec<u8> {
        match self {
            Io::Pipe(p) => p.read(cx, n).await,
            Io::File(f, at, _) => { cx.lot(n).await; let mut v = vec![0; n]; let k = f.read(at.get(), &mut v).unwrap_or(0); at.set(at.get() + k as u64); v.truncate(k); v }
            Io::Text(t) => { let mut t = t.borrow_mut(); let k = n.min(t.len()); t.drain(..k).collect() }
            Io::Queue(q) => exec::take(cx, q, n).await,
            Io::Keys(t) => { let e = crate::pty::End::new(t, false); let mut b = vec![0; n]; let k = cx.until(|| e.read(&mut b).unwrap_or(Some(0))).await; b.truncate(k); b }
            _ => vec![],
        }
    }
    pub fn tty(&self) -> bool { matches!(self, Io::Tty(_) | Io::Packet(_, _, true) | Io::Keys(_)) }
    fn close(&self) { if let Io::Pipe(p) = self { p.shut.set(true); } }
}
#[derive(Clone)]
pub struct Fds { pub i: Io, pub o: Io, pub e: Io }

// ---- the language ----
#[derive(Clone, Debug)]
pub enum Part { Lit(String), Quo(String), Var(String, String, String, bool), Sub(Rc<Node>, bool), Math(String, bool) }
pub type Word = Vec<Part>;
#[derive(Clone, Debug)]
pub enum To { Read(Word), Write(Word), Append(Word), Dup(String), Here(Word), Both(Word) }
#[derive(Clone, Debug)]
pub enum Node {
    Cmd(Vec<(String, Word)>, Vec<Word>, Vec<(u32, To)>),
    Pipe(Vec<Node>), Not(Box<Node>), And(Box<Node>, Box<Node>), Or(Box<Node>, Box<Node>), Seq(Vec<Node>), Bg(Box<Node>),
    If(Vec<(Node, Node)>, Option<Box<Node>>), While(Box<Node>, Box<Node>, bool), For(String, Option<Vec<Word>>, Box<Node>), Case(Word, Vec<(Vec<Word>, Node)>),
    Sub(Box<Node>), With(Box<Node>, Vec<(u32, To)>), Func(String, Rc<Node>),
}
/// Why a text is no program: it goes on, or it is wrong.
#[derive(Debug, PartialEq)]
pub enum Bad { More, At(String) }
type P<T> = Result<T, Bad>;
pub struct Parser { s: Vec<char>, i: usize, here: Vec<(usize, String, bool, bool)>, docs: Vec<String> }
fn name_char(c: char, first: bool) -> bool { c == '_' || c.is_ascii_alphabetic() || !first && c.is_ascii_digit() }
const ENDS: [&str; 10] = ["then", "else", "elif", "fi", "do", "done", "esac", "}", ")", ";;"];
impl Parser {
    pub fn parse(s: &str) -> P<Node> {
        let mut p = Parser { s: s.chars().collect(), i: 0, here: vec![], docs: vec![] };
        let n = p.list()?;
        if p.i < p.s.len() { return Err(p.bad()); }
        if !p.here.is_empty() { return Err(Bad::More); }
        Ok(if p.docs.is_empty() { n } else { let d = std::mem::take(&mut p.docs); fill(n, &d) })
    }
    fn bad(&self) -> Bad { if self.i >= self.s.len() { Bad::More } else { let t: String = self.s[self.i..].iter().take_while(|c| !c.is_whitespace()).take(20).collect(); Bad::At(format!("syntax error: unexpected '{}'", if t.is_empty() { "newline" } else { &t })) } }
    fn peek(&self) -> char { self.s.get(self.i).copied().unwrap_or('\0') }
    fn at(&self, t: &str) -> bool { t.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&c)) }
    fn blank(&mut self) { loop { match self.peek() { ' ' | '\t' | '\r' => self.i += 1, '\\' if self.s.get(self.i + 1) == Some(&'\n') => self.i += 2, '#' if self.i == 0 || self.s[self.i - 1].is_whitespace() || matches!(self.s[self.i - 1], ';' | '&' | '|' | '(') => while self.i < self.s.len() && self.peek() != '\n' { self.i += 1; }, _ => break } } }
    fn newline(&mut self) -> P<()> {
        self.i += 1;
        for (k, end, tabs, _) in std::mem::take(&mut self.here) {
            let mut t = String::new();
            loop {
                if self.i >= self.s.len() { return Err(Bad::More); }
                let l: String = self.s[self.i..].iter().take_while(|c| **c != '\n').collect();
                self.i += l.chars().count() + 1;
                let l = if tabs { l.trim_start_matches('\t').to_string() } else { l };
                if l == end { break; }
                t.push_str(&l);
                t.push('\n');
            }
            self.docs[k] = t;
        }
        Ok(())
    }
    fn blanks(&mut self) -> P<()> { loop { self.blank(); if self.peek() == '\n' && self.i < self.s.len() { self.newline()?; } else { return Ok(()); } } }
    /// A reserved word that stands here by itself
    fn word_is(&self, w: &str) -> bool { self.at(w) && (!w.chars().all(|c| c.is_ascii_alphabetic()) || self.s.get(self.i + w.len()).map_or(true, |c| c.is_whitespace() || ";&|()<>".contains(*c))) }
    fn eat(&mut self, w: &str) -> P<()> { self.blanks()?; if self.word_is(w) { self.i += w.chars().count(); Ok(()) } else { Err(self.bad()) } }
    fn list(&mut self) -> P<Node> {
        let mut v = vec![];
        loop {
            self.blanks()?;
            if self.i >= self.s.len() || ENDS.iter().any(|w| self.word_is(w)) { break; }
            let n = self.and_or()?;
            self.blank();
            if self.peek() == '&' && !self.at("&&") { self.i += 1; v.push(Node::Bg(Box::new(n))); continue; }
            v.push(n);
            if self.at(";;") { break; }
            match self.peek() { ';' => self.i += 1, '\n' => {} _ if self.i >= self.s.len() || ENDS.iter().any(|w| self.word_is(w)) => break, _ => return Err(self.bad()) }
        }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Node::Seq(v) })
    }
    fn and_or(&mut self) -> P<Node> {
        let mut n = self.pipeline()?;
        loop {
            self.blank();
            if self.at("&&") { self.i += 2; self.blanks()?; n = Node::And(Box::new(n), Box::new(self.pipeline()?)); }
            else if self.at("||") { self.i += 2; self.blanks()?; n = Node::Or(Box::new(n), Box::new(self.pipeline()?)); }
            else { return Ok(n); }
        }
    }
    fn pipeline(&mut self) -> P<Node> {
        self.blank();
        if self.word_is("!") && self.s.get(self.i + 1).map_or(false, |c| c.is_whitespace()) { self.i += 1; return Ok(Node::Not(Box::new(self.pipeline()?))); }
        let mut v = vec![self.command()?];
        loop { self.blank(); if self.peek() == '|' && !self.at("||") { self.i += 1; self.blanks()?; v.push(self.command()?); } else { break; } }
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Node::Pipe(v) })
    }
    fn command(&mut self) -> P<Node> {
        self.blank();
        let n = if self.peek() == '(' { self.i += 1; let n = self.list()?; self.eat(")")?; Node::Sub(Box::new(n)) }
            else if self.word_is("{") && self.s.get(self.i + 1).map_or(true, |c| c.is_whitespace()) { self.i += 1; let n = self.list()?; self.eat("}")?; Node::With(Box::new(n), vec![]) }
            else if self.word_is("if") {
                let mut v = vec![];
                let mut other = None;
                self.i += 2;
                loop {
                    let c = self.list()?;
                    self.eat("then")?;
                    v.push((c, self.list()?));
                    self.blanks()?;
                    if self.word_is("elif") { self.i += 4; continue; }
                    if self.word_is("else") { self.i += 4; other = Some(Box::new(self.list()?)); }
                    self.eat("fi")?;
                    break;
                }
                Node::If(v, other)
            }
            else if self.word_is("while") || self.word_is("until") { let u = self.at("until"); self.i += 5; let c = self.list()?; self.eat("do")?; let b = self.list()?; self.eat("done")?; Node::While(Box::new(c), Box::new(b), u) }
            else if self.word_is("for") {
                self.i += 3;
                self.blank();
                let v = self.name();
                if v.is_empty() { return Err(self.bad()); }
                self.blanks()?;
                let mut l = None;
                if self.word_is("in") { self.i += 2; let mut w = vec![]; loop { self.blank(); if self.i >= self.s.len() || matches!(self.peek(), ';' | '\n') { break; } let x = self.word()?; if x.is_empty() { return Err(self.bad()); } w.push(x); } l = Some(w); }
                self.blank();
                if self.peek() == ';' { self.i += 1; }
                self.eat("do")?;
                let b = self.list()?;
                self.eat("done")?;
                Node::For(v, l, Box::new(b))
            }
            else if self.word_is("case") {
                self.i += 4;
                self.blank();
                let w = self.word()?;
                self.eat("in")?;
                let mut v = vec![];
                loop {
                    self.blanks()?;
                    if self.word_is("esac") { self.i += 4; break; }
                    if self.peek() == '(' { self.i += 1; }
                    let mut p = vec![];
                    loop { self.blank(); let x = self.word()?; if x.is_empty() { return Err(self.bad()); } p.push(x); self.blank(); if self.peek() == '|' { self.i += 1; } else { break; } }
                    self.eat(")")?;
                    let b = self.list()?;
                    v.push((p, b));
                    self.blanks()?;
                    if self.at(";;") { self.i += 2; }
                }
                Node::Case(w, v)
            }
            else {
                let from = self.i;
                let f = if self.word_is("function") { self.i += 8; self.blank(); true } else { false };
                let n = self.name();
                self.blank();
                let call = self.at("()");
                if call { self.i += 2; }
                if !n.is_empty() && (f || call) { self.blanks()?; let b = self.command()?; return Ok(Node::Func(n, Rc::new(b))); }
                self.i = from;
                return self.simple();
            };
        let mut r = vec![];
        loop { self.blank(); match self.redir()? { Some(x) => r.push(x), None => break } }
        Ok(match n { Node::With(n, _) => Node::With(n, r), n if r.is_empty() => n, n => Node::With(Box::new(n), r) })
    }
    fn name(&mut self) -> String { let mut v = String::new(); while self.i < self.s.len() && name_char(self.peek(), v.is_empty()) { v.push(self.peek()); self.i += 1; } v }
    fn simple(&mut self) -> P<Node> {
        let (mut set, mut w, mut r) = (vec![], vec![], vec![]);
        loop {
            self.blank();
            if let Some(x) = self.redir()? { r.push(x); continue; }
            if self.i >= self.s.len() || ";&|\n()".contains(self.peek()) { break; }
            if w.is_empty() { let from = self.i; let n = self.name(); if !n.is_empty() && self.peek() == '=' { self.i += 1; set.push((n, self.word()?)); continue; } self.i = from; }
            w.push(self.word()?);
        }
        if set.is_empty() && w.is_empty() && r.is_empty() { return Err(self.bad()); }
        Ok(Node::Cmd(set, w, r))
    }
    fn redir(&mut self) -> P<Option<(u32, To)>> {
        let from = self.i;
        let mut fd = None;
        if self.at("&>") { self.i += 2; self.blank(); return Ok(Some((1, To::Both(self.word()?)))); }
        while self.peek().is_ascii_digit() { fd = Some(fd.unwrap_or(0) * 10 + self.peek() as u32 - 48); self.i += 1; }
        let (k, n) = if self.at("<<<") { (3, 3) } else if self.at("<<") { (2, 2) } else if self.at("<") { (0, 1) } else if self.at(">>") { (4, 2) } else if self.at(">") { (1, 1) } else { self.i = from; return Ok(None) };
        self.i += n;
        if k == 2 {
            let tabs = self.peek() == '-';
            if tabs { self.i += 1; }
            self.blank();
            let w = self.word()?;
            let raw = w.iter().any(|p| matches!(p, Part::Quo(_)));
            let end = w.iter().map(|p| match p { Part::Lit(s) | Part::Quo(s) => s.as_str(), _ => "" }).collect::<String>();
            self.docs.push(String::new());
            let k = self.docs.len() - 1;
            self.here.push((k, end, tabs, raw));
            return Ok(Some((0, To::Here(vec![Part::Var(k.to_string(), "<<".into(), if raw { "raw".into() } else { String::new() }, true)]))));
        }
        if matches!(k, 0 | 1) && self.peek() == '|' { self.i += 1; }
        if self.peek() == '&' { self.i += 1; let mut d = String::new(); while self.peek().is_ascii_digit() || self.peek() == '-' { d.push(self.peek()); self.i += 1; } if d.is_empty() { return Err(self.bad()); } return Ok(Some((fd.unwrap_or(if k == 0 { 0 } else { 1 }), To::Dup(d)))); }
        self.blank();
        let w = self.word()?;
        if w.is_empty() { return Err(self.bad()); }
        Ok(Some(match k { 0 => (fd.unwrap_or(0), To::Read(w)), 1 => (fd.unwrap_or(1), To::Write(w)), 3 => { let mut w = w; w.push(Part::Quo("\n".into())); (0, To::Here(w)) } _ => (fd.unwrap_or(1), To::Append(w)) }))
    }
    /// One word, quotes and all. Empty if there is none.
    fn word(&mut self) -> P<Word> {
        let mut v: Word = vec![];
        while self.i < self.s.len() {
            let c = self.peek();
            if c.is_whitespace() || ";&|()<>".contains(c) { break; }
            self.i += 1;
            match c {
                '\'' => { let mut t = String::new(); loop { if self.i >= self.s.len() { return Err(Bad::More); } let c = self.peek(); self.i += 1; if c == '\'' { break; } t.push(c); } v.push(Part::Quo(t)); }
                '"' => { let n = v.len(); self.quoted(&mut v, '"')?; if v.len() == n { v.push(Part::Quo(String::new())); } }
                '\\' => { if self.i >= self.s.len() { return Err(Bad::More); } let c = self.peek(); self.i += 1; if c != '\n' { v.push(Part::Quo(c.to_string())); } }
                '$' | '`' => { let p = self.dollar(c, false)?; v.push(p); }
                _ => match v.last_mut() { Some(Part::Lit(t)) => t.push(c), _ => v.push(Part::Lit(c.to_string())) },
            }
        }
        Ok(v)
    }
    fn quoted(&mut self, v: &mut Word, end: char) -> P<()> {
        loop {
            if self.i >= self.s.len() { if end == '\0' { return Ok(()); } return Err(Bad::More); }
            let c = self.peek();
            self.i += 1;
            let c = match c {
                c if c == end => return Ok(()),
                '\\' if self.i < self.s.len() && matches!(self.peek(), '$' | '`' | '"' | '\\' | '\n') => { let c = self.peek(); self.i += 1; if c == '\n' { continue; } c }
                '$' | '`' => { let p = self.dollar(c, true)?; v.push(p); continue; }
                c => c,
            };
            match v.last_mut() { Some(Part::Quo(t)) => t.push(c), _ => v.push(Part::Quo(c.to_string())) }
        }
    }
    fn dollar(&mut self, c: char, q: bool) -> P<Part> {
        if c == '`' {
            let mut t = String::new();
            loop { if self.i >= self.s.len() { return Err(Bad::More); } let c = self.peek(); self.i += 1; if c == '`' { break; } if c == '\\' && matches!(self.peek(), '`' | '\\' | '$') { t.push(self.peek()); self.i += 1; } else { t.push(c); } }
            return Ok(Part::Sub(Rc::new(Parser::parse(&t)?), q));
        }
        if self.at("((") {
            let (from, mut d) = (self.i + 2, 0);
            self.i += 2;
            while self.i < self.s.len() { match self.peek() { '(' => d += 1, ')' if d == 0 => break, ')' => d -= 1, _ => {} } self.i += 1; }
            if !self.at("))") { return Err(if self.i >= self.s.len() { Bad::More } else { self.bad() }); }
            let t = self.s[from..self.i].iter().collect();
            self.i += 2;
            return Ok(Part::Math(t, q));
        }
        match self.peek() {
            '(' => { self.i += 1; let n = self.list()?; self.eat(")")?; Ok(Part::Sub(Rc::new(n), q)) }
            '{' => {
                self.i += 1;
                let mut op = String::new();
                if self.peek() == '#' && self.s.get(self.i + 1) != Some(&'}') { op = "#len".into(); self.i += 1; }
                let mut n = self.name();
                if n.is_empty() { while self.peek().is_ascii_digit() { n.push(self.peek()); self.i += 1; } }
                if n.is_empty() { n.push(self.peek()); self.i += 1; }
                let (from, mut d) = (self.i, 0);
                while self.i < self.s.len() { match self.peek() { '{' => d += 1, '}' if d == 0 => break, '}' => d -= 1, '\\' => self.i += 1, _ => {} } self.i += 1; }
                if self.i >= self.s.len() { return Err(Bad::More); }
                let rest: String = self.s[from..self.i].iter().collect();
                self.i += 1;
                if !op.is_empty() { return Ok(Part::Var(n, op, String::new(), q)); }
                let k = [":-", ":=", ":+", ":?", "##", "%%", "//", "-", "=", "+", "?", "#", "%", "/", ":"].iter().find(|o| rest.starts_with(*o)).copied().unwrap_or("");
                if k.is_empty() && !rest.is_empty() { return Err(Bad::At("bad substitution".into())); }
                Ok(Part::Var(n, k.into(), rest[k.len()..].into(), q))
            }
            c if name_char(c, true) => Ok(Part::Var(self.name(), String::new(), String::new(), q)),
            c if c.is_ascii_digit() || "?$#@*!-".contains(c) && self.i < self.s.len() => { self.i += 1; Ok(Part::Var(c.to_string(), String::new(), String::new(), q)) }
            _ => Ok(if q { Part::Quo("$".into()) } else { Part::Lit("$".into()) }),
        }
    }
}
/// Put the texts of here-documents where they belong.
fn fill(n: Node, d: &[String]) -> Node {
    let r = |v: Vec<(u32, To)>| -> Vec<(u32, To)> { v.into_iter().map(|(f, t)| (f, match t { To::Here(w) => { let w = match &w[..] { [Part::Var(k, o, raw, _)] if o == "<<" => { let t = d[k.parse::<usize>().unwrap()].clone(); if raw == "raw" { vec![Part::Quo(t)] } else { let mut p = Parser { s: t.chars().collect(), i: 0, here: vec![], docs: vec![] }; let mut v = vec![]; let _ = p.quoted(&mut v, '\0'); v } } _ => w }; To::Here(w) } t => t })).collect() };
    let b = |n: Box<Node>| Box::new(fill(*n, d));
    match n {
        Node::Cmd(a, w, x) => Node::Cmd(a, w, r(x)),
        Node::Pipe(v) => Node::Pipe(v.into_iter().map(|n| fill(n, d)).collect()),
        Node::Seq(v) => Node::Seq(v.into_iter().map(|n| fill(n, d)).collect()),
        Node::Not(n) => Node::Not(b(n)), Node::Bg(n) => Node::Bg(b(n)), Node::Sub(n) => Node::Sub(b(n)),
        Node::And(x, y) => Node::And(b(x), b(y)), Node::Or(x, y) => Node::Or(b(x), b(y)),
        Node::If(v, e) => Node::If(v.into_iter().map(|(x, y)| (fill(x, d), fill(y, d))).collect(), e.map(b)),
        Node::While(x, y, u) => Node::While(b(x), b(y), u),
        Node::For(v, l, n) => Node::For(v, l, b(n)),
        Node::Case(w, v) => Node::Case(w, v.into_iter().map(|(p, n)| (p, fill(n, d))).collect()),
        Node::With(n, x) => Node::With(b(n), r(x)),
        n => n,
    }
}

/// Does a name fit a pattern? Characters that were quoted stand for themselves.
pub fn glob(p: &[(char, bool)], s: &[char]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(('*', false)) => (0..=s.len()).any(|i| glob(&p[1..], &s[i..])),
        Some(('?', false)) => !s.is_empty() && glob(&p[1..], &s[1..]),
        Some(('[', false)) => {
            let c = match s.first() { Some(c) => *c, None => return false };
            let neg = matches!(p.get(1), Some(('!' | '^', false)));
            let mut i = 1 + neg as usize;
            let (from, mut hit) = (i, false);
            loop {
                match p.get(i) {
                    None => return c == '[' && glob(&p[1..], &s[1..]),
                    Some((']', false)) if i > from => break,
                    Some((a, _)) => if p.get(i + 1).map_or(false, |x| x.0 == '-') && p.get(i + 2).map_or(false, |x| x.0 != ']') { hit |= *a <= c && c <= p[i + 2].0; i += 3; } else { hit |= *a == c; i += 1; },
                }
            }
            hit != neg && glob(&p[i + 1..], &s[1..])
        }
        Some((c, _)) => s.first() == Some(c) && glob(&p[1..], &s[1..]),
    }
}
pub fn plain(s: &str) -> Vec<(char, bool)> { s.chars().map(|c| (c, false)).collect() }
pub fn like(p: &str, s: &str) -> bool { glob(&plain(p), &s.chars().collect::<Vec<_>>()) }

// ---- the shell itself ----
#[derive(Clone)]
pub struct Sh {
    pub cx: Cx, pub vars: BTreeMap<String, String>, pub exported: std::collections::BTreeSet<String>, pub cwd: String, pub status: i32, pub args: Vec<String>,
    funcs: BTreeMap<String, Rc<Node>>, /* exit asked for */ pub over: Option<i32>, /* break or continue: how many loops, which */ pub jump: Option<(u32, bool)>, pub back: Option<i32>, deep: u32, pub flags: String, /* whom it belongs to */ pub uid: u32,
}
type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;
impl Sh {
    pub fn new(cx: Cx) -> Sh {
        let mut s = Sh { cx, vars: BTreeMap::new(), exported: Default::default(), cwd: "/".into(), status: 0, args: vec!["sh".into()], funcs: BTreeMap::new(), over: None, jump: None, back: None, deep: 0, flags: String::new(), uid: 0 };
        for (k, v) in [("PATH", "/product/bin:/apex/com.android.runtime/bin:/apex/com.android.art/bin:/system/bin:/vendor/bin"), ("HOME", "/"), ("SHELL", "/system/bin/sh"), ("HOSTNAME", "tinydroid"), ("TMPDIR", "/data/local/tmp"), ("ANDROID_ROOT", "/system"), ("ANDROID_DATA", "/data"), ("ANDROID_STORAGE", "/storage"), ("EXTERNAL_STORAGE", "/sdcard"), ("ANDROID_ART_ROOT", "/apex/com.android.art"), ("ANDROID_BOOTLOGO", "1"), ("TERM", "dumb")] { s.vars.insert(k.into(), v.into()); s.exported.insert(k.into()); }
        let u = s.cx.uid();
        s.turn(u);
        s
    }
    /// From now on it belongs to somebody else.
    pub fn turn(&mut self, uid: u32) { self.uid = uid; let n = super::cmds::user(uid); for k in ["USER", "LOGNAME"] { self.set(k, &n); self.exported.insert(k.into()); } }
    /// A path as the file system wants it
    pub fn path(&self, p: &str) -> String { crate::vfs::norm(&if p.starts_with('/') { p.to_string() } else { format!("{}/{p}", self.cwd) }) }
    fn var(&self, n: &str) -> Option<String> {
        Some(match n {
            "?" => self.status.to_string(), "$" => "4000".into(), "#" => (self.args.len() - 1).to_string(), "@" | "*" => self.args[1..].join(" "), "!" => String::new(), "-" => self.flags.clone(), "PWD" => self.cwd.clone(),
            "RANDOM" => { let mut b = [0u8; 2]; self.cx.vm().host.random(&mut b); (u16::from_le_bytes(b) >> 1).to_string() }
            n => if let Ok(i) = n.parse::<usize>() { return self.args.get(i).cloned() } else { return self.vars.get(n).cloned() },
        })
    }
    pub fn set(&mut self, k: &str, v: &str) { self.vars.insert(k.into(), v.into()); }
    /// These and no others: name=value
    pub fn environment(&mut self, l: Vec<String>) { self.vars.clear(); self.exported.clear(); self.inherit(l); }
    /// These as well
    pub fn inherit(&mut self, l: Vec<String>) { for x in l { if let Some((n, v)) = x.split_once('=') { self.set(n, v); self.exported.insert(n.into()); } } }
    /// Words to arguments: variables, commands, arithmetic, spaces, patterns.
    async fn fields(&mut self, w: &Word, fd: &Fds, split: bool) -> Result<Vec<Vec<(char, bool)>>, String> {
        let mut out: Vec<Vec<(char, bool)>> = vec![];
        let mut cur: Option<Vec<(char, bool)>> = None;
        for (i, p) in w.iter().enumerate() {
            let (t, q) = match p {
                Part::Lit(s) => {
                    let mut s = s.clone();
                    if i == 0 && s.starts_with('~') && (s.len() == 1 || s.starts_with("~/")) { s = format!("{}{}", self.var("HOME").unwrap_or_default().trim_end_matches('/'), &s[1..]); if s.is_empty() { s.push('/'); } }
                    cur.get_or_insert_default().extend(s.chars().map(|c| (c, false)));
                    continue;
                }
                Part::Quo(s) => { cur.get_or_insert_default().extend(s.chars().map(|c| (c, true))); continue; }
                Part::Var(n, o, _, true) if n == "@" && o.is_empty() => {
                    // each argument stays one
                    for (k, a) in self.args[1..].iter().enumerate() { if k > 0 { out.extend(cur.take()); } cur.get_or_insert_default().extend(a.chars().map(|c| (c, true))); }
                    continue;
                }
                Part::Var(n, o, x, q) => (self.param(n, o, x, fd).await?, *q),
                Part::Math(x, q) => { let mut p = Parser { s: x.chars().collect(), i: 0, here: vec![], docs: vec![] }; let mut v = vec![]; p.quoted(&mut v, '\0').map_err(|_| "bad arithmetic".to_string())?; let x = Box::pin(self.text(&v, fd)).await?; (math(self, &x)?.to_string(), *q) }
                Part::Sub(n, q) => {
                    let t = Rc::new(RefCell::new(vec![]));
                    let mut s = self.clone();
                    let st = s.run(n, Fds { o: Io::Text(t.clone()), ..fd.clone() }).await;
                    self.status = s.over.unwrap_or(st);
                    let b = t.take();
                    (String::from_utf8_lossy(&b).trim_end_matches('\n').to_string(), *q)
                }
            };
            if q || !split { cur.get_or_insert_default().extend(t.chars().map(|c| (c, q))); continue; }
            let sep = self.var("IFS").unwrap_or(" \t\n".into());
            for c in t.chars() { if sep.contains(c) { if cur.is_some() || !c.is_whitespace() { out.push(cur.take().unwrap_or_default()); } } else { cur.get_or_insert_default().push((c, false)); } }
        }
        out.extend(cur);
        Ok(out)
    }
    async fn param(&mut self, n: &str, o: &str, x: &str, fd: &Fds) -> Result<String, String> {
        let v = self.var(n);
        if o.is_empty() { return Ok(v.unwrap_or_default()); }
        if o == "#len" { return Ok(v.unwrap_or_default().chars().count().to_string()); }
        let w = { let mut p = Parser { s: x.chars().collect(), i: 0, here: vec![], docs: vec![] }; let mut w = vec![]; while p.i < p.s.len() { let k = p.word().map_err(|_| "bad substitution".to_string())?; w.extend(k); if p.i < p.s.len() { w.push(Part::Lit(p.s[p.i].to_string())); p.i += 1; } } w };
        let have = v.as_ref().map_or(false, |s| !o.starts_with(':') || !s.is_empty());
        match o.trim_start_matches(':') {
            "-" => return if have { Ok(v.unwrap()) } else { Box::pin(self.text(&w, fd)).await },
            "+" => return if have { Box::pin(self.text(&w, fd)).await } else { Ok(String::new()) },
            "=" => return if have { Ok(v.unwrap()) } else { let t = Box::pin(self.text(&w, fd)).await?; self.set(n, &t); Ok(t) },
            "?" => return if have { Ok(v.unwrap()) } else { let t = Box::pin(self.text(&w, fd)).await?; Err(format!("{n}: {}", if t.is_empty() { "parameter null or not set" } else { &t })) },
            _ => {}
        }
        let s: Vec<char> = v.unwrap_or_default().chars().collect();
        if o == ":" {
            let t = Box::pin(self.text(&w, fd)).await?;
            let (a, b) = t.split_once(':').map_or((t.as_str(), None), |(a, b)| (a, Some(b)));
            let a = math(self, a)?;
            let a = (if a < 0 { (s.len() as i64 + a).max(0) } else { a.min(s.len() as i64) }) as usize;
            let e = match b { Some(b) => { let b = math(self, b)?; (if b < 0 { (s.len() as i64 + b).max(a as i64) } else { (a as i64).saturating_add(b).min(s.len() as i64) }) as usize } None => s.len() };
            return Ok(s[a..e].iter().collect());
        }
        if o == "/" || o == "//" {
            let (a, b) = { let mut k = 0; let c: Vec<char> = x.chars().collect(); while k < c.len() && c[k] != '/' { if c[k] == '\\' { k += 1; } k += 1; } (c[..k.min(c.len())].iter().collect::<String>(), c.get(k + 1..).unwrap_or(&[]).iter().collect::<String>()) };
            let sub = |t: &str| -> Word { let mut p = Parser { s: t.chars().collect(), i: 0, here: vec![], docs: vec![] }; p.word().unwrap_or_default() };
            let p: Vec<(char, bool)> = Box::pin(self.fields(&sub(&a), fd, false)).await?.into_iter().flatten().collect();
            let b = Box::pin(self.text(&sub(&b), fd)).await?;
            let (mut r, mut i) = (String::new(), 0);
            while i < s.len() { match (i + 1..=s.len()).rev().find(|e| glob(&p, &s[i..*e])) { Some(e) if !p.is_empty() => { r.push_str(&b); i = e; if o == "/" { r.extend(&s[i..]); break; } } _ => { r.push(s[i]); i += 1; } } }
            return Ok(r);
        }
        let p: Vec<(char, bool)> = Box::pin(self.fields(&w, fd, false)).await?.into_iter().flatten().collect();
        let n = s.len();
        Ok(match o {
            "#" => (0..=n).find(|i| glob(&p, &s[..*i])).map_or(&s[..], |i| &s[i..]),
            "##" => (0..=n).rev().find(|i| glob(&p, &s[..*i])).map_or(&s[..], |i| &s[i..]),
            "%" => (0..=n).rev().find(|i| glob(&p, &s[*i..])).map_or(&s[..], |i| &s[..i]),
            _ => (0..=n).find(|i| glob(&p, &s[*i..])).map_or(&s[..], |i| &s[..i]),
        }.iter().collect())
    }
    /// One word that is not split
    async fn text(&mut self, w: &Word, fd: &Fds) -> Result<String, String> { Ok(self.fields(w, fd, false).await?.into_iter().flatten().map(|c| c.0).collect()) }
    fn matches(&self, f: &[(char, bool)]) -> Vec<String> {
        if !f.iter().any(|c| !c.1 && "*?[".contains(c.0)) { return vec![]; }
        let abs = f.first().map_or(false, |c| c.0 == '/');
        let mut at: Vec<String> = vec![if abs { "/".into() } else { String::new() }];
        for part in f.split(|c| c.0 == '/').filter(|p| !p.is_empty()) {
            let mut next = vec![];
            for d in at {
                let j = |n: &str| if d.is_empty() || d.ends_with('/') { format!("{d}{n}") } else { format!("{d}/{n}") };
                if !part.iter().any(|c| !c.1 && "*?[".contains(c.0)) { let n = j(&part.iter().map(|c| c.0).collect::<String>()); if cmds::stat(&self.cx, &self.path(&n), true).is_ok() { next.push(n); } continue; }
                for n in cmds::list(&self.cx, &self.path(&d)).unwrap_or_default() { if (part[0].0 == '.' || !n.starts_with('.')) && glob(part, &n.chars().collect::<Vec<_>>()) { next.push(j(&n)); } }
            }
            at = next;
        }
        at.sort();
        at
    }
    async fn words(&mut self, w: &[Word], fd: &Fds) -> Result<Vec<String>, String> {
        let mut v = vec![];
        for x in w { for f in self.fields(x, fd, true).await? { let m = self.matches(&f); if m.is_empty() { v.push(f.iter().map(|c| c.0).collect()); } else { v.extend(m); } } }
        Ok(v)
    }
    async fn redirect(&mut self, r: &[(u32, To)], fd: &mut Fds) -> Result<(), String> {
        for (n, t) in r {
            let open = |sh: &Sh, p: &str, fl: i32| -> Result<Io, String> { if p == "/dev/null" { return Ok(Io::Null); } let f = sh.path(p); File::open(&sh.cx, &f, fl, 0o666).map(|f| Io::File(Rc::new(f), Default::default(), fl & crate::vfs::O_APPEND != 0)).map_err(|e| format!("can't {} {p}: {}", if fl == 0 { "open" } else { "create" }, strerror(e))) };
            let io = match t {
                To::Read(w) => { let p = self.text(w, fd).await?; open(self, &p, 0)? }
                To::Write(w) | To::Both(w) => { let p = self.text(w, fd).await?; open(self, &p, 0o1101)? }
                To::Append(w) => { let p = self.text(w, fd).await?; open(self, &p, 0o2101)? }
                To::Here(w) => Io::Text(Rc::new(RefCell::new(self.text(w, fd).await?.into_bytes()))),
                To::Dup(d) => match d.as_str() { "0" => fd.i.clone(), "1" => fd.o.clone(), "2" => fd.e.clone(), _ => Io::Null },
            };
            if let To::Both(_) = t { fd.e = io.clone(); }
            match n { 0 => fd.i = io, 1 => fd.o = io, 2 => fd.e = io, _ => {} }
        }
        Ok(())
    }
    /// Shall the program go on after this command?
    fn stop(&self) -> bool { self.over.is_some() || self.jump.is_some() || self.back.is_some() }
    pub fn run<'a>(&'a mut self, n: &'a Node, fd: Fds) -> Fut<'a, i32> { Box::pin(async move { let r = self.step(n, fd).await; self.status = r; if r != 0 && self.flags.contains('e') && matches!(n, Node::Cmd(..) | Node::Pipe(_)) { self.over.get_or_insert(r); } r }) }
    async fn step(&mut self, n: &Node, mut fd: Fds) -> i32 {
        let bad = |e: String| format!("/system/bin/sh: {e}\n");
        match n {
            Node::Seq(v) => { let mut r = 0; for n in v { r = self.run(n, fd.clone()).await; if self.stop() { break; } } r }
            Node::And(a, b) => { let e = self.flags.contains('e'); if e { self.flags = self.flags.replace('e', ""); } let r = self.run(a, fd.clone()).await; if e { self.flags.push('e'); } if r != 0 || self.stop() { r } else { self.run(b, fd).await } }
            Node::Or(a, b) => { let e = self.flags.contains('e'); if e { self.flags = self.flags.replace('e', ""); } let r = self.run(a, fd.clone()).await; if e { self.flags.push('e'); } if r == 0 || self.stop() { r } else { self.run(b, fd).await } }
            Node::Not(n) => { let e = self.flags.contains('e'); if e { self.flags = self.flags.replace('e', ""); } let r = self.run(n, fd).await; if e { self.flags.push('e'); } (r == 0) as i32 }
            // nothing stays behind: a command in the background is waited for
            Node::Bg(n) => { let mut s = self.clone(); s.run(n, fd).await; 0 }
            Node::Sub(n) => { let mut s = self.clone(); let r = s.run(n, fd).await; s.over.unwrap_or(r) }
            Node::With(n, r) => { if let Err(e) = self.redirect(r, &mut fd).await { fd.e.write(&self.cx, bad(e).as_bytes()).await; return 1; } self.run(n, fd).await }
            Node::Func(k, b) => { self.funcs.insert(k.clone(), b.clone()); 0 }
            Node::If(v, other) => {
                let e = self.flags.contains('e');
                for (c, b) in v { if e { self.flags = self.flags.replace('e', ""); } let r = self.run(c, fd.clone()).await; if e { self.flags.push('e'); } if self.stop() { return r; } if r == 0 { return self.run(b, fd).await; } }
                match other { Some(b) => self.run(b, fd).await, None => 0 }
            }
            Node::While(c, b, until) => {
                let mut r = 0;
                loop {
                    let e = self.flags.contains('e');
                    if e { self.flags = self.flags.replace('e', ""); }
                    let k = self.run(c, fd.clone()).await;
                    if e { self.flags.push('e'); }
                    if self.stop() || (k == 0) == *until { break; }
                    r = self.run(b, fd.clone()).await;
                    if self.leave_loop() { break; }
                    self.cx.turn().await;
                }
                r
            }
            Node::For(v, l, b) => {
                let l = match l { Some(l) => match self.words(l, &fd).await { Ok(l) => l, Err(e) => { fd.e.write(&self.cx, bad(e).as_bytes()).await; return 1; } }, None => self.args[1..].to_vec() };
                let mut r = 0;
                for x in l { self.set(v, &x); r = self.run(b, fd.clone()).await; if self.leave_loop() { break; } }
                r
            }
            Node::Case(w, v) => {
                let t: Vec<char> = self.text(w, &fd).await.unwrap_or_default().chars().collect();
                for (p, b) in v { for p in p { let p: Vec<_> = self.fields(p, &fd, false).await.unwrap_or_default().into_iter().flatten().collect(); if glob(&p, &t) { return self.run(b, fd).await; } } }
                0
            }
            Node::Pipe(v) => {
                let mut jobs: Vec<Fut<i32>> = vec![];
                let mut i = fd.i.clone();
                for (k, n) in v.iter().enumerate() {
                    let last = k + 1 == v.len();
                    let p: Rc<Pipe> = Default::default();
                    let f = Fds { i: std::mem::replace(&mut i, Io::Pipe(p.clone())), o: if last { fd.o.clone() } else { Io::Pipe(p) }, e: fd.e.clone() };
                    let mut s = self.clone();
                    jobs.push(Box::pin(async move { let (i, o) = (f.i.clone(), f.o.clone()); let r = s.run(n, f).await; if !last { o.close(); } if k > 0 { if let Io::Pipe(p) = &i { p.gone.set(true); } } s.over.unwrap_or(r) }));
                }
                let mut r = vec![None; jobs.len()];
                poll_fn(|w| { let mut all = true; for (j, r) in jobs.iter_mut().zip(r.iter_mut()) { if r.is_none() { match j.as_mut().poll(w) { Poll::Ready(v) => *r = Some(v), Poll::Pending => all = false } } } if all { Poll::Ready(()) } else { Poll::Pending } }).await;
                r.last().copied().flatten().unwrap_or(0)
            }
            Node::Cmd(set, w, r) => {
                let a = match self.words(w, &fd).await { Ok(a) => a, Err(e) => { fd.e.write(&self.cx, bad(e).as_bytes()).await; self.over.get_or_insert(1); return 1; } };
                let mut v = vec![];
                for (k, w) in set { match self.text(w, &fd).await { Ok(t) => v.push((k.clone(), t)), Err(e) => { fd.e.write(&self.cx, bad(e).as_bytes()).await; return 1; } } }
                if let Err(e) = self.redirect(r, &mut fd).await { fd.e.write(&self.cx, bad(e).as_bytes()).await; return 1; }
                if a.is_empty() { for (k, t) in v { self.set(&k, &t); } return if set.iter().any(|s| s.1.iter().any(|p| matches!(p, Part::Sub(..)))) { self.status } else { 0 }; }
                if self.flags.contains('x') { fd.e.write(&self.cx, format!("+ {}\n", a.join(" ")).as_bytes()).await; }
                // settings before a command are for this command only
                let old: Vec<(String, Option<String>, bool)> = v.iter().map(|(k, _)| (k.clone(), self.vars.get(k).cloned(), self.exported.contains(k))).collect();
                for (k, t) in &v { self.set(k, t); self.exported.insert(k.clone()); }
                let r = self.call(a, fd).await;
                for (k, t, x) in old { match t { Some(t) => self.set(&k, &t), None => { self.vars.remove(&k); } } if !x { self.exported.remove(&k); } }
                r
            }
        }
    }
    fn leave_loop(&mut self) -> bool { if self.over.is_some() || self.back.is_some() { return true; } match self.jump.take() { None => false, Some((n, c)) => { if n > 1 { self.jump = Some((n - 1, c)); true } else { !c } } } }
    /// Run a command with its arguments.
    pub fn call(&mut self, a: Vec<String>, fd: Fds) -> Fut<'_, i32> {
        Box::pin(async move {
            if self.deep > 60 { fd.e.write(&self.cx, b"/system/bin/sh: too deep\n").await; return 1; }
            self.deep += 1;
            let r = if let Some(f) = self.funcs.get(&a[0]).cloned() {
                let mut old = a;
                old[0] = self.args[0].clone();
                std::mem::swap(&mut old, &mut self.args);
                let r = self.run(&f, fd).await;
                self.args = old;
                self.back.take().unwrap_or(r)
            } else { cmds::run(self, a, fd).await };
            self.deep -= 1;
            r
        })
    }
    /// Run a text; the result is the exit code.
    pub fn eval<'a>(&'a mut self, s: &'a str, fd: Fds) -> Fut<'a, i32> {
        Box::pin(async move {
            match Parser::parse(s) {
                Ok(n) => self.run(&n, fd).await,
                Err(e) => { let m = match e { Bad::More => "syntax error: unexpected EOF".into(), Bad::At(m) => m }; fd.e.write(&self.cx, format!("/system/bin/sh: {m}\n").as_bytes()).await; self.over = Some(1); 1 }
            }
        })
    }
}

/// Whole numbers, variables and the operators of C
pub fn math(sh: &mut Sh, s: &str) -> Result<i64, String> {
    struct M<'a> { s: Vec<char>, i: usize, sh: &'a mut Sh }
    const OPS: [&[&str]; 10] = [&["||"], &["&&"], &["|"], &["^"], &["&"], &["==", "!="], &["<=", ">=", "<", ">"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"]];
    impl M<'_> {
        fn sp(&mut self) { while self.i < self.s.len() && self.s[self.i].is_whitespace() { self.i += 1; } }
        fn at(&self, t: &str) -> bool { t.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&c)) }
        fn top(&mut self) -> Result<i64, String> { let c = self.bin(0)?; self.sp(); if self.at("?") { self.i += 1; let a = self.top()?; self.sp(); if !self.at(":") { return Err("expected :".into()); } self.i += 1; let b = self.top()?; return Ok(if c != 0 { a } else { b }); } Ok(c) }
        fn bin(&mut self, l: usize) -> Result<i64, String> {
            if l == OPS.len() { return self.un(); }
            let mut a = self.bin(l + 1)?;
            loop {
                self.sp();
                let o = match OPS[l].iter().find(|o| self.at(o)) { Some(o) => *o, None => return Ok(a) };
                let next = self.s.get(self.i + o.len()).copied().unwrap_or(' ');
                if o.len() == 1 && (next == '=' && !"<>".contains(o) || "|&<>".contains(o) && next.to_string() == o) { return Ok(a); }
                self.i += o.len();
                let b = self.bin(l + 1)?;
                a = match o { "||" => (a != 0 || b != 0) as i64, "&&" => (a != 0 && b != 0) as i64, "|" => a | b, "^" => a ^ b, "&" => a & b, "==" => (a == b) as i64, "!=" => (a != b) as i64, "<=" => (a <= b) as i64, ">=" => (a >= b) as i64, "<" => (a < b) as i64, ">" => (a > b) as i64, "<<" => a.wrapping_shl(b as u32), ">>" => a.wrapping_shr(b as u32), "+" => a.wrapping_add(b), "-" => a.wrapping_sub(b), "*" => a.wrapping_mul(b), _ if b == 0 => return Err("divide by zero".into()), "/" => a.wrapping_div(b), _ => a.wrapping_rem(b) };
            }
        }
        fn un(&mut self) -> Result<i64, String> {
            self.sp();
            let c = self.s.get(self.i).copied().unwrap_or('\0');
            match c {
                '-' if !self.at("--") => { self.i += 1; Ok(self.un()?.wrapping_neg()) } '+' if !self.at("++") => { self.i += 1; self.un() } '!' => { self.i += 1; Ok((self.un()? == 0) as i64) } '~' => { self.i += 1; Ok(!self.un()?) }
                '(' => { self.i += 1; let v = self.top()?; self.sp(); if !self.at(")") { return Err("missing )".into()); } self.i += 1; Ok(v) }
                c if c.is_ascii_digit() => { let mut t = String::new(); while self.i < self.s.len() && self.s[self.i].is_ascii_alphanumeric() { t.push(self.s[self.i]); self.i += 1; } num(&t).ok_or(format!("{t}: bad number")) }
                c if name_char(c, true) || c == '+' || c == '-' => {
                    let pre = if c == '+' { 1 } else if c == '-' { -1 } else { 0 };
                    if pre != 0 { self.i += 2; self.sp(); }
                    let mut n = String::new();
                    while self.i < self.s.len() && name_char(self.s[self.i], n.is_empty()) { n.push(self.s[self.i]); self.i += 1; }
                    let v = self.sh.var(&n).and_then(|v| num(v.trim())).unwrap_or(0) + pre;
                    self.sp();
                    if pre != 0 { self.sh.set(&n, &v.to_string()); return Ok(v); }
                    if self.at("++") || self.at("--") { let d = if self.at("++") { 1 } else { -1 }; self.i += 2; self.sh.set(&n, &(v + d).to_string()); return Ok(v); }
                    for o in ["+=", "-=", "*=", "/=", "%=", "="] { if self.at(o) && !self.at("==") { self.i += o.len(); let b = self.top()?; let r = match o { "=" => b, "+=" => v + b, "-=" => v - b, "*=" => v * b, _ if b == 0 => return Err("divide by zero".into()), "/=" => v.wrapping_div(b), _ => v.wrapping_rem(b) }; self.sh.set(&n, &r.to_string()); return Ok(r); } }
                    Ok(v)
                }
                _ => Err("bad arithmetic".into()),
            }
        }
    }
    if s.trim().is_empty() { return Ok(0); }
    let mut m = M { s: s.chars().collect(), i: 0, sh };
    let v = m.top()?;
    m.sp();
    if m.i < m.s.len() { return Err(format!("{}: bad arithmetic", s.trim())); }
    Ok(v)
}
pub fn num(t: &str) -> Option<i64> { let (n, t) = t.strip_prefix('-').map_or((false, t), |t| (true, t)); let v = if let Some(h) = t.strip_prefix("0x").or(t.strip_prefix("0X")) { i64::from_str_radix(h, 16).ok()? } else if t.len() > 1 && t.starts_with('0') { i64::from_str_radix(t, 8).ok()? } else { t.parse().ok()? }; Some(if n { -v } else { v }) }

// ---- a session ----
/// Run what adb asks for. With the second version of the protocol, input comes in packets and the exit code goes back.
pub async fn session(cx: Cx, o: &[String], cmd: &str, rx: Rc<Pipe>, tx: Rc<Pipe>) {
    let has = |k: &str| o.iter().any(|x| x == k);
    let v2 = has("v2");
    let tty = if v2 { has("pty") } else { cmd.is_empty() && !has("raw") };
    let mut sh = Sh::new(cx.clone());
    if let Some(t) = o.iter().find_map(|x| x.strip_prefix("TERM=")) { sh.set("TERM", t); }
    let inp: Rc<Pipe> = if v2 { Default::default() } else { rx.clone() };
    let out = if v2 { Io::Packet(1, tx.clone(), tty) } else if tty { Io::Tty(tx.clone()) } else { Io::Pipe(tx.clone()) };
    let fd = Fds { i: Io::Pipe(inp.clone()), o: out.clone(), e: if v2 && !tty { Io::Packet(2, tx.clone(), false) } else { out } };
    // packets in: input, its end, and the size of the window
    let c = cx.clone();
    let (i2, r2) = (inp.clone(), rx.clone());
    let mut feed: Job = Box::pin(async move {
        if !v2 { return std::future::pending().await; }
        loop {
            let h = match r2.exact(&c, 5).await { Some(h) => h, None => break };
            let mut n = word(&h[1..]) as usize;
            while n > 0 { let b = r2.read(&c, n.min(16 << 10)).await; if b.is_empty() { break; } n -= b.len(); if h[0] == 0 { i2.write(&c, &b).await; } }
            if h[0] == 4 { break; }
        }
        i2.shut.set(true);
        std::future::pending().await
    });
    let mut run: Pin<Box<dyn Future<Output = i32> + '_>> = Box::pin(async {
        if !tty { if cmd.is_empty() { return program(&mut sh, fd).await; } let r = sh.eval(cmd, fd).await; return sh.over.unwrap_or(r); }
        let mut app = None;
        match nested(&sh, cmd, &fd).await { Some(Ok(n)) => (sh, app) = n, Some(Err(c)) => return c, None if cmd.is_empty() => {} None => return watch(&mut sh, cmd, &inp, &fd, &mut vec![]).await }
        let (cx, mut ahead) = (sh.cx.clone(), vec![]);
        let l = interactive(&mut sh, inp.clone(), fd, &mut ahead);
        match app { Some(a) => cx.named(&a, l).await, None => l.await }
    });
    let code = poll_fn(|w| { let _ = feed.as_mut().poll(w); run.as_mut().poll(w) }).await;
    drop(run);
    if v2 { cx.until(|| if tx.gone.get() || tx.q.borrow().len() < ROOM * 2 { Some(()) } else { None }).await; tx.q.borrow_mut().extend([3, 1, 0, 0, 0, code as u8]); }
}
/// A program at a terminal that an app has (/dev/ptmx). The shell without anything to do is for a person; all others are run as if somebody had typed them.
pub async fn terminal(sh: &mut Sh, a: Vec<String>, t: &Rc<crate::pty::Pty>, fd: Fds) -> i32 {
    let [rows, cols, ..] = t.size.get();
    if cols > 0 { sh.set("COLUMNS", &cols.to_string()); sh.set("LINES", &rows.to_string()); }
    let script = a.iter().skip(1).any(|x| !x.starts_with('-') || x.contains('c'));
    if !a[0].ends_with("/sh") || script { return cmds::run(sh, a, Fds { i: Io::Keys(t.clone()), ..fd }).await; }
    t.shell.set(true);
    let r = interactive(sh, t.inp.clone(), fd, &mut vec![]).await;
    t.shell.set(false);
    r
}
/// Run a command with a terminal in front of it: Ctrl-C ends it, Ctrl-D ends its input. What was typed but not read stays in `ahead`.
async fn watch(sh: &mut Sh, s: &str, inp: &Rc<Pipe>, fd: &Fds, ahead: &mut Vec<u8>) -> i32 {
    let cx = sh.cx.clone();
    let p: Rc<Pipe> = Default::default();
    let mut line: Vec<u8> = vec![];
    let r = {
        let mut run = sh.eval(s, Fds { i: Io::Pipe(p.clone()), ..fd.clone() });
        poll_fn(|w| {
            let b: Vec<u8> = inp.q.borrow_mut().drain(..).collect();
            if !b.is_empty() { cx.moved(); }
            let mut echo = vec![];
            for c in b {
                match c {
                    3 => { if let Io::Packet(_, t, _) | Io::Tty(t) = &fd.o { let m = b"^C"; let mut q = t.q.borrow_mut(); if v2(&fd.o) { q.extend([1, 2, 0, 0, 0]); } q.extend(m); } return Poll::Ready(130); }
                    4 => { if line.is_empty() { p.shut.set(true); } else { p.q.borrow_mut().extend(line.drain(..)); } }
                    8 | 127 => if line.pop().is_some() { echo.extend(b"\x08 \x08"); },
                    b'\r' | b'\n' => { line.push(b'\n'); echo.extend(b"\r\n"); p.q.borrow_mut().extend(line.drain(..)); }
                    c => { line.push(c); echo.push(c); }
                }
            }
            if !echo.is_empty() { if let Io::Packet(_, t, _) | Io::Tty(t) = &fd.o { let mut q = t.q.borrow_mut(); if v2(&fd.o) { q.push_back(1); q.extend((echo.len() as u32).to_le_bytes()); } q.extend(&echo); } }
            if inp.shut.get() { p.shut.set(true); }
            run.as_mut().poll(w)
        }).await
    };
    if r == 130 && !matches!(sh.over, Some(_)) { fd.o.write(&cx, b"\n").await; sh.jump = None; sh.back = None; sh.deep = 0; }
    ahead.extend(p.q.take());
    ahead.extend(line);
    sh.over.unwrap_or(r)
}
fn v2(o: &Io) -> bool { matches!(o, Io::Packet(..)) }
/// A program on standard input: command by command, because commands may read from there, too.
pub async fn program(sh: &mut Sh, fd: Fds) -> i32 {
    let cx = sh.cx.clone();
    let mut text = String::new();
    loop {
        let mut l = vec![];
        let mut end = false;
        loop { let b = fd.i.read(&cx, 1).await; if b.is_empty() { end = true; break; } l.push(b[0]); if b[0] == b'\n' { break; } }
        text.push_str(&String::from_utf8_lossy(&l));
        if end && text.trim().is_empty() { return sh.over.unwrap_or(sh.status); }
        if !end && Parser::parse(&text).is_err_and(|e| e == Bad::More) { continue; }
        sh.status = sh.eval(&std::mem::take(&mut text), fd.clone()).await;
        if let Some(c) = sh.over { return c; }
    }
}
/// `sh` or `run-as APP` and nothing else at a terminal: a shell in the shell, with everything the outer one can, and the app that it is for; or its exit code if it
/// cannot be. None: it is another command.
async fn nested(sh: &Sh, line: &str, fd: &Fds) -> Option<Result<(Sh, Option<String>), i32>> {
    match line.split_whitespace().collect::<Vec<_>>()[..] {
        ["sh"] => Some(Ok((sh.clone(), None))),
        ["run-as", p] => Some(match super::droid::enter(sh, p).await { Ok(s) => Ok((s, Some(p.into()))), Err(e) => { fd.e.write(&sh.cx, e.as_bytes()).await; Err(1) } }),
        _ => None,
    }
}
/// A person at a terminal
async fn interactive(sh: &mut Sh, inp: Rc<Pipe>, fd: Fds, ahead: &mut Vec<u8>) -> i32 {
    let cx = sh.cx.clone();
    if !sh.flags.contains('i') { sh.flags.push('i'); }
    let mut hist: Vec<String> = vec![];
    let mut text = String::new();
    loop {
        let p = if text.is_empty() { format!("{}:{} {} ", sh.var("HOSTNAME").unwrap_or_default(), sh.cwd, '$') } else { "> ".into() };
        let l = match edit(sh, &p, &inp, &fd.o, &mut hist, ahead).await { Some(Some(l)) => l, Some(None) => { text.clear(); sh.status = 130; continue; } None => return sh.status };
        text.push_str(&l);
        text.push('\n');
        if text.trim().is_empty() { text.clear(); continue; }
        if Parser::parse(&text).is_err_and(|e| e == Bad::More) { continue; }
        let t = std::mem::take(&mut text);
        if hist.last().map_or(true, |h| *h != t.trim_end()) { hist.push(t.trim_end().into()); if hist.len() > 100 { hist.remove(0); } }
        match nested(sh, &t, &fd).await {
            Some(Ok((mut s, app))) => { let l = Box::pin(interactive(&mut s, inp.clone(), fd.clone(), ahead)); sh.status = match app { Some(a) => cx.named(&a, l).await, None => l.await }; if cx.leaving() { return sh.status; } continue; }
            Some(Err(c)) => { sh.status = c; continue; }
            None => {}
        }
        let ok = Parser::parse(&t).is_ok();
        sh.status = watch(sh, &t, &inp, &fd, ahead).await;
        // a mistake does not end the shell
        if !ok { sh.over = None; }
        if let Some(c) = sh.over { return c; }
        if cx.leaving() { return sh.status; }
    }
}
/// Read a line with the keys people use. None: the end; Some(None): Ctrl-C.
async fn edit(sh: &Sh, prompt: &str, inp: &Pipe, o: &Io, hist: &mut Vec<String>, ahead: &mut Vec<u8>) -> Option<Option<String>> {
    let cx = &sh.cx;
    let (mut l, mut at): (Vec<char>, usize) = (vec![], 0);
    let mut h = hist.len();
    let mut kept = String::new();
    o.write(cx, prompt.as_bytes()).await;
    let mut raw: Vec<u8> = vec![];
    loop {
        let c = if ahead.is_empty() { let b = cx.until(|| { if let Some(c) = inp.q.borrow_mut().pop_front() { return Some(Some(c)); } if inp.shut.get() || cx.leaving() { Some(None) } else { None } }).await; match b { Some(c) => c, None => { o.write(cx, b"\n").await; return None; } } } else { ahead.remove(0) };
        let show = |l: &Vec<char>, at: usize| { let back = l.len() - at; format!("\r{prompt}{}\x1b[K{}", l.iter().collect::<String>(), if back > 0 { format!("\x1b[{back}D") } else { String::new() }) };
        match c {
            b'\r' | b'\n' => { o.write(cx, b"\r\n").await; return Some(Some(l.into_iter().collect())); }
            3 => { o.write(cx, b"^C\r\n").await; return Some(None); }
            4 if l.is_empty() => { o.write(cx, b"\r\n").await; return None; }
            8 | 127 => if at > 0 { at -= 1; l.remove(at); let s = if at == l.len() { "\x08 \x08".into() } else { show(&l, at) }; o.write(cx, s.as_bytes()).await; },
            1 => { at = 0; o.write(cx, show(&l, at).as_bytes()).await; }
            5 => { at = l.len(); o.write(cx, show(&l, at).as_bytes()).await; }
            11 => { l.truncate(at); o.write(cx, show(&l, at).as_bytes()).await; }
            12 => { o.write(cx, format!("\x1b[H\x1b[2J{}", show(&l, at)).as_bytes()).await; }
            21 => { l.drain(..at); at = 0; o.write(cx, show(&l, at).as_bytes()).await; }
            23 => { let mut k = at; while k > 0 && l[k - 1] == ' ' { k -= 1; } while k > 0 && l[k - 1] != ' ' { k -= 1; } l.drain(k..at); at = k; o.write(cx, show(&l, at).as_bytes()).await; }
            9 => {
                // the rest of a file name, as far as there is only one way to go on
                let from = l[..at].iter().rposition(|c| " =<>|;&\"'".contains(*c)).map_or(0, |i| i + 1);
                let w: String = l[from..at].iter().collect();
                let (d, n) = w.rfind('/').map_or(("", w.as_str()), |i| (&w[..=i], &w[i + 1..]));
                let v: Vec<String> = cmds::list(cx, &sh.path(d)).unwrap_or_default().into_iter().filter(|x| x.starts_with(n) && (!n.is_empty() || !x.starts_with('.'))).collect();
                if let Some(f) = v.first() {
                    let mut k = f.chars().count();
                    for x in &v { k = k.min(f.chars().zip(x.chars()).take_while(|(a, b)| a == b).count()); }
                    let mut add: String = f.chars().take(k).skip(n.chars().count()).collect();
                    if v.len() == 1 { add.push(if cmds::stat(cx, &sh.path(&format!("{d}{f}")), true).map_or(false, |s| s.mode & 0o170000 == 0o040000) { '/' } else { ' ' }); }
                    if add.is_empty() && v.len() > 1 { o.write(cx, format!("\r\n{}\r\n", v.join("  ")).as_bytes()).await; }
                    for c in add.chars() { l.insert(at, c); at += 1; }
                    o.write(cx, show(&l, at).as_bytes()).await;
                }
            }
            27 => {
                let next = async |ahead: &mut Vec<u8>| if ahead.is_empty() { inp.read(cx, 1).await.first().copied().unwrap_or(0) } else { ahead.remove(0) };
                let k = next(ahead).await;
                if k != b'[' && k != b'O' { continue; }
                let mut k = next(ahead).await;
                let mut n = 0;
                while k.is_ascii_digit() || k == b';' { n = if k == b';' { 0 } else { n * 10 + (k - 48) as u32 }; k = next(ahead).await; }
                match (k, n) {
                    (b'A', _) if h > 0 => { if h == hist.len() { kept = l.iter().collect(); } h -= 1; l = hist[h].chars().collect(); at = l.len(); }
                    (b'B', _) if h < hist.len() => { h += 1; l = hist.get(h).unwrap_or(&kept).chars().collect(); at = l.len(); }
                    (b'C', _) if at < l.len() => at += 1,
                    (b'D', _) if at > 0 => at -= 1,
                    (b'H', _) | (b'~', 1) => at = 0,
                    (b'F', _) | (b'~', 4) => at = l.len(),
                    (b'~', 3) if at < l.len() => { l.remove(at); }
                    _ => continue,
                }
                o.write(cx, show(&l, at).as_bytes()).await;
            }
            c if c < 32 => {}
            c => {
                raw.push(c);
                if let Ok(t) = std::str::from_utf8(&raw) { let end = at == l.len(); let t = t.to_string(); raw.clear(); for c in t.chars() { l.insert(at, c); at += 1; } let s = if end { t } else { show(&l, at) }; o.write(cx, s.as_bytes()).await; } else if raw.len() > 3 { raw.clear(); }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language() {
        for s in ["echo a b", "a=1; if [ $a = 1 ]; then echo x; elif true; then y; else z; fi", "for i in 1 2 3; do echo $i; done | sort", "while read l; do echo \"$l\"; done < /x", "case $x in a|b) echo 1;; *) echo 2;; esac", "f() { echo $1; }; f 2>&1 >/dev/null", "( cd /; ls ) && echo ${a:-b} $((1 + 2)) `id`", "cat <<E\nhello $x\nE\necho 2", "! true", "export A=\"x y\"; exec logcat -v 'a b'"] { assert!(Parser::parse(s).is_ok(), "{s}: {:?}", Parser::parse(s).err()); }
        for s in ["if true", "echo 'a", "echo \"a", "a |", "a &&", "for i in 1; do", "(a", "$(a", "cat <<E\nx\n"] { assert_eq!(Parser::parse(s).err(), Some(Bad::More), "{s}"); }
        for s in ["fi", "a ;; b", "| a", ") x"] { assert!(matches!(Parser::parse(s), Err(Bad::At(_))), "{s}"); }
        assert!(like("*.apk", "a.apk") && like("[a-c]?*", "bxx") && !like("[!a]", "a") && like("a*b*c", "aXbYc"));
    }
}
