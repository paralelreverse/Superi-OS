//! From the text of a shader to a list of words: comments, numbers, and the preprocessor.
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, PartialEq, Debug)]
pub enum T { Id(Rc<str>), I(i32), U(u32), F(f32), P(&'static str), End }
#[derive(Clone, Debug)]
pub struct Tok { pub t: T, pub line: u32, first: bool, space: bool }
/// Line and message
pub type Err = (u32, String);
pub fn fail<X>(line: u32, m: impl Into<String>) -> Result<X, Err> { Err((line, m.into())) }

const PUNCT: [&str; 47] = ["<<=", ">>=", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "^^", "+=", "-=", "*=", "/=", "%=", "&=", "^=", "|=", "##", "(", ")", "[", "]", "{", "}", ".", ",", ";", ":", "?", "+", "-", "*", "/", "%", "<", ">", "=", "!", "~", "&", "|", "^", "#"];

fn words(s: &str) -> Result<Vec<Tok>, Err> {
    let b = s.as_bytes();
    let (mut i, mut line, mut first, mut space) = (0, 1, true, false);
    let mut v: Vec<Tok> = Vec::with_capacity(b.len() / 4);
    while i < b.len() {
        let c = b[i];
        match c {
            b'\n' => { line += 1; first = true; i += 1; continue; }
            b'\\' if b.get(i + 1) == Some(&b'\n') => { line += 1; i += 2; space = true; continue; }
            b'\\' if b.get(i + 1) == Some(&b'\r') && b.get(i + 2) == Some(&b'\n') => { line += 1; i += 3; space = true; continue; }
            b' ' | b'\t' | b'\r' | 11 | 12 | 0 => { space = true; i += 1; continue; }
            b'/' if b.get(i + 1) == Some(&b'/') => { while i < b.len() && b[i] != b'\n' { i += 1; } continue; }
            b'/' if b.get(i + 1) == Some(&b'*') => { i += 2; while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') { if b[i] == b'\n' { line += 1; } i += 1; } i += 2; space = true; continue; }
            _ => {}
        }
        let at = i;
        let t = if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') { i += 1; }
            T::Id(s[at..i].into())
        } else if c.is_ascii_digit() || c == b'.' && b.get(i + 1).map_or(false, |d| d.is_ascii_digit()) {
            if c == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X')) {
                i += 2;
                let mut n = 0u32;
                while i < b.len() && b[i].is_ascii_hexdigit() { n = n << 4 | (b[i] as char).to_digit(16).unwrap(); i += 1; }
                if matches!(b.get(i), Some(b'u' | b'U')) { i += 1; T::U(n) } else { T::I(n as i32) }
            } else {
                let mut real = false;
                while i < b.len() {
                    match b[i] { b'0'..=b'9' => {} b'.' => real = true, b'e' | b'E' if b.get(i + 1).map_or(false, |d| d.is_ascii_digit() || matches!(d, b'+' | b'-')) => { real = true; i += 1; } _ => break }
                    i += 1;
                }
                let n = &s[at..i];
                match b.get(i) {
                    Some(b'u' | b'U') if !real => { i += 1; T::U(if n.len() > 1 && n.starts_with('0') { u32::from_str_radix(n, 8).unwrap_or(0) } else { n.parse::<u64>().unwrap_or(0) as u32 }) }
                    Some(b'f' | b'F') => { i += 1; T::F(n.parse().unwrap_or(0.)) }
                    Some(b'l') if matches!(b.get(i + 1), Some(b'f')) => { i += 2; T::F(n.parse().unwrap_or(0.)) }
                    _ if real => T::F(n.parse().unwrap_or(0.)),
                    _ => T::I(if n.len() > 1 && n.starts_with('0') { u32::from_str_radix(n, 8).unwrap_or(0) as i32 } else { n.parse::<u64>().unwrap_or(0) as u32 as i32 }),
                }
            }
        } else {
            match PUNCT.iter().find(|p| b[i..].starts_with(p.as_bytes())) { Some(p) => { i += p.len(); T::P(p) } None => { if c >= 128 || c == b'@' || c == b'$' || c == b'"' || c == b'\'' || c == b'`' || c == b'\\' { i += 1; if c >= 128 { continue; } return fail(line, format!("'{}' : unexpected character", c as char)); } return fail(line, "unexpected character"); } }
        };
        v.push(Tok { t, line, first, space });
        first = false;
        space = false;
    }
    Ok(v)
}

#[derive(Clone)]
struct Macro { args: Option<Vec<Rc<str>>>, body: Vec<Tok> }
pub struct Source { pub toks: Vec<Tok>, pub version: u32, pub ext: Vec<String> }
/// What `#extension` may ask for
pub const EXT: &[&str] = &["GL_OES_standard_derivatives", "GL_OES_EGL_image_external", "GL_OES_EGL_image_external_essl3", "GL_EXT_shader_texture_lod", "GL_EXT_frag_depth", "GL_OES_texture_3D", "GL_EXT_shadow_samplers", "GL_EXT_draw_buffers", "GL_EXT_separate_shader_objects"];

struct Pp { m: HashMap<Rc<str>, Macro>, out: Vec<Tok> }
impl Pp {
    /// Replace macros in a list of words.
    fn expand(&self, v: &[Tok], hidden: &mut Vec<Rc<str>>, out: &mut Vec<Tok>) -> Result<(), Err> {
        let mut i = 0;
        while i < v.len() {
            let n = match &v[i].t { T::Id(n) => n, _ => { out.push(v[i].clone()); i += 1; continue; } };
            let line = v[i].line;
            // macros that double each other make a word into millions
            if out.len() > 1 << 20 { return fail(line, "a macro becomes too long"); }
            if &**n == "__LINE__" { out.push(Tok { t: T::I(line as i32), ..v[i].clone() }); i += 1; continue; }
            let m = match self.m.get(n) { Some(m) if !hidden.contains(n) => m, _ => { out.push(v[i].clone()); i += 1; continue; } };
            let mut body = vec![];
            match &m.args {
                None => { body.extend(m.body.iter().map(|t| Tok { line, ..t.clone() })); i += 1; }
                Some(names) => {
                    if v.get(i + 1).map(|t| &t.t) != Some(&T::P("(")) { out.push(v[i].clone()); i += 1; continue; }
                    let mut j = i + 2;
                    let mut args: Vec<Vec<Tok>> = vec![vec![]];
                    let mut deep = 0;
                    loop {
                        let t = match v.get(j) { Some(t) => t, None => return fail(line, format!("'{n}' : macro call without end")) };
                        j += 1;
                        match &t.t {
                            T::P("(") => deep += 1,
                            T::P(")") => { if deep == 0 { break; } deep -= 1; }
                            T::P(",") if deep == 0 => { args.push(vec![]); continue; }
                            _ => {}
                        }
                        args.last_mut().unwrap().push(t.clone());
                    }
                    if names.is_empty() && args.len() == 1 && args[0].is_empty() { args.clear(); }
                    if args.len() != names.len() { return fail(line, format!("'{n}' : wrong number of arguments of a macro")); }
                    let mut full = vec![];
                    for a in &args { let mut o = vec![]; self.expand(a, hidden, &mut o)?; full.push(o); }
                    for t in &m.body {
                        if let T::Id(x) = &t.t { if let Some(k) = names.iter().position(|p| p == x) { body.extend(full[k].iter().map(|t| Tok { line, ..t.clone() })); continue; } }
                        body.push(Tok { line, ..t.clone() });
                    }
                    i = j;
                }
            }
            if body.len() > 1 << 20 { return fail(line, "a macro becomes too long"); }
            hidden.push(n.clone());
            // a macro that ends in the name of another one, whose arguments come behind it
            if let Some(Tok { t: T::Id(l), .. }) = body.last() { if v.get(i).map(|t| &t.t) == Some(&T::P("(")) && self.m.get(l).map_or(false, |m| m.args.is_some()) && !hidden.contains(l) {
                let mut deep = 0;
                while i < v.len() { body.push(v[i].clone()); match v[i].t { T::P("(") => deep += 1, T::P(")") => deep -= 1, _ => {} } i += 1; if deep == 0 { break; } }
            } }
            self.expand(&body, hidden, out)?;
            hidden.pop();
        }
        Ok(())
    }
    fn test(&self, v: &[Tok], line: u32) -> Result<bool, Err> {
        // `defined` comes before macros are replaced
        let mut w = vec![];
        let mut i = 0;
        while i < v.len() {
            if v[i].t == T::Id("defined".into()) {
                let par = v.get(i + 1).map(|t| &t.t) == Some(&T::P("("));
                let n = match v.get(i + 1 + par as usize) { Some(Tok { t: T::Id(n), .. }) => n, _ => return fail(line, "'defined' : a name is missing") };
                w.push(Tok { t: T::I(self.m.contains_key(n) as i32), ..v[i].clone() });
                i += if par { 4 } else { 2 };
            } else { w.push(v[i].clone()); i += 1; }
        }
        let mut o = vec![];
        self.expand(&w, &mut vec![], &mut o)?;
        let mut p = 0;
        let r = Self::sum(&o, &mut p, 0, line)?;
        if p < o.len() { return fail(line, "unexpected words in #if"); }
        Ok(r != 0)
    }
    fn sum(v: &[Tok], p: &mut usize, least: u8, line: u32) -> Result<i64, Err> {
        let mut a = match v.get(*p).map(|t| t.t.clone()) {
            Some(T::I(n)) => { *p += 1; n as i64 }
            Some(T::U(n)) => { *p += 1; n as i64 }
            Some(T::Id(_)) => { *p += 1; 0 }
            Some(T::P("(")) => { *p += 1; let r = Self::sum(v, p, 0, line)?; if v.get(*p).map(|t| &t.t) != Some(&T::P(")")) { return fail(line, "missing ) in #if"); } *p += 1; r }
            Some(T::P(o @ ("!" | "-" | "+" | "~"))) => { *p += 1; let r = Self::sum(v, p, 20, line)?; match o { "!" => (r == 0) as i64, "-" => -r, "~" => !r, _ => r } }
            _ => return fail(line, "#if needs a number"),
        };
        loop {
            let (o, l) = match v.get(*p).map(|t| &t.t) { Some(T::P(o)) => (*o, match *o { "*" | "/" | "%" => 10, "+" | "-" => 9, "<<" | ">>" => 8, "<" | ">" | "<=" | ">=" => 7, "==" | "!=" => 6, "&" => 5, "^" => 4, "|" => 3, "&&" => 2, "||" => 1, _ => 0 }), _ => return Ok(a) };
            if l == 0 || l <= least { return Ok(a); }
            *p += 1;
            let b = Self::sum(v, p, l, line)?;
            a = match o { "*" => a.wrapping_mul(b), "/" => if b == 0 { 0 } else { a.wrapping_div(b) }, "%" => if b == 0 { 0 } else { a.wrapping_rem(b) }, "+" => a + b, "-" => a - b, "<<" => a << (b & 31), ">>" => a >> (b & 31), "<" => (a < b) as i64, ">" => (a > b) as i64, "<=" => (a <= b) as i64, ">=" => (a >= b) as i64, "==" => (a == b) as i64, "!=" => (a != b) as i64, "&" => a & b, "^" => a ^ b, "|" => a | b, "&&" => (a != 0 && b != 0) as i64, _ => (a != 0 || b != 0) as i64 };
        }
    }
}
/// Everything up to the words that the parser sees
pub fn read(s: &str) -> Result<Source, Err> {
    let v = words(s)?;
    let mut version = 100;
    if v.len() > 2 && v[0].t == T::P("#") && v[1].t == T::Id("version".into()) { if let T::I(n) = v[2].t { version = n as u32; } }
    if !matches!(version, 100 | 300 | 310 | 320) { return fail(1, format!("version '{version}' is not supported")); }
    let mut p = Pp { m: HashMap::new(), out: Vec::with_capacity(v.len()) };
    let one = |n: i32| Macro { args: None, body: vec![Tok { t: T::I(n), line: 0, first: false, space: false }] };
    for (n, x) in [("GL_ES", 1), ("__VERSION__", version as i32), ("__FILE__", 0), ("GL_FRAGMENT_PRECISION_HIGH", 1)] { p.m.insert(n.into(), one(x)); }
    for e in EXT { p.m.insert((*e).into(), one(1)); }
    let mut ext = vec![];
    // open #ifs: is this part used, was one of its parts used
    let mut open: Vec<(bool, bool)> = vec![];
    let (mut i, mut from) = (0, 0);
    let mut hid = vec![];
    while i <= v.len() {
        let dir = i < v.len() && v[i].first && v[i].t == T::P("#");
        if !dir && i < v.len() { i += 1; continue; }
        // plain text up to here
        if open.iter().all(|o| o.0) && from < i { let mut o = std::mem::take(&mut p.out); p.expand(&v[from..i], &mut hid, &mut o)?; p.out = o; }
        if i == v.len() { break; }
        let line = v[i].line;
        let mut e = i + 1;
        while e < v.len() && !v[e].first { e += 1; }
        let w = &v[i + 1..e];
        i = e;
        from = e;
        let on = open.iter().all(|o| o.0);
        let name = match w.first() { Some(Tok { t: T::Id(n), .. }) => n.clone(), None => continue, _ => { if on { return fail(line, "'#' : unknown directive"); } continue; } };
        let id = |k: usize| match w.get(k) { Some(Tok { t: T::Id(n), .. }) => Ok(n.clone()), _ => fail(line, format!("#{name} needs a name")) };
        match &*name {
            "ifdef" => { let y = on && p.m.contains_key(&id(1)?); open.push((y, y || !on)); }
            "ifndef" => { let y = on && !p.m.contains_key(&id(1)?); open.push((y, y || !on)); }
            "if" => { let y = on && p.test(&w[1..], line)?; open.push((y, y || !on)); }
            "elif" => { let above = open.len() > 0 && open[..open.len() - 1].iter().all(|o| o.0); let done = match open.last() { Some(o) => o.1, None => return fail(line, "#elif without #if") }; let y = above && !done && p.test(&w[1..], line)?; let o = open.last_mut().unwrap(); *o = (y, o.1 || y); }
            "else" => match open.last_mut() { Some(o) => { *o = (!o.1, true); } None => return fail(line, "#else without #if") },
            "endif" => if open.pop().is_none() { return fail(line, "#endif without #if"); },
            _ if !on => {}
            "define" => {
                let n = id(1)?;
                if n.starts_with("GL_") { return fail(line, format!("'{n}' : names of macros must not begin with GL_")); }
                let m = if w.get(2).map_or(false, |t| t.t == T::P("(") && !t.space) {
                    let mut a = vec![];
                    let mut k = 3;
                    loop { match w.get(k).map(|t| &t.t) { Some(T::P(")")) => break, Some(T::P(",")) => {} Some(T::Id(x)) => a.push(x.clone()), _ => return fail(line, "#define : bad list of arguments") } k += 1; }
                    Macro { args: Some(a), body: w[k + 1..].to_vec() }
                } else { Macro { args: None, body: w[2..].to_vec() } };
                p.m.insert(n, m);
            }
            "undef" => { p.m.remove(&id(1)?); }
            "error" => return fail(line, format!("#error {}", w[1..].iter().map(|t| match &t.t { T::Id(s) => s.to_string(), T::P(s) => s.to_string(), T::I(n) => n.to_string(), t => format!("{t:?}") }).collect::<Vec<_>>().join(" "))),
            "extension" => {
                let n = id(1)?;
                let how = id(3).unwrap_or("enable".into());
                if &*n == "all" { continue; }
                if EXT.contains(&&*n) { if &*how != "disable" { ext.push(n.to_string()); } } else if &*how == "require" { return fail(line, format!("extension '{n}' is not supported")); }
            }
            "version" => if i != 0 && line > 1 && !p.out.is_empty() { return fail(line, "#version must come first"); },
            "pragma" | "line" => {}
            n => return fail(line, format!("'#{n}' : unknown directive")),
        }
    }
    if !open.is_empty() { return fail(v.last().map_or(1, |t| t.line), "missing #endif"); }
    let line = v.last().map_or(1, |t| t.line);
    p.out.push(Tok { t: T::End, line, first: true, space: true });
    Ok(Source { toks: p.out, version, ext })
}
