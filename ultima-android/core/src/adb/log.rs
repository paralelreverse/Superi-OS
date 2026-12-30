//! The last lines of the log, for logcat. A ring that is written once and read when somebody asks:
//! a line costs a copy. It holds whole records, the oldest ones make room.
const CAP: usize = 256 << 10;
const HEAD: usize = 20;
#[derive(Clone)]
pub struct Line { pub ms: i64, pub tid: u32, pub prio: u8, pub tag: String, pub text: String }
/// `head` and `tail` count bytes since the start; `(position % CAP)` is where they lie.
#[derive(Default)]
pub struct Ring { b: Vec<u8>, pub head: u64, pub tail: u64 }
impl Ring {
    fn len_at(&self, at: u64) -> usize { let i = at as usize % CAP; if CAP - i < HEAD { return CAP - i; } u32::from_le_bytes(self.b[i..i + 4].try_into().unwrap()) as usize }
    pub fn add(&mut self, ms: i64, tid: u32, prio: i32, tag: &str, text: &str) {
        let cut = |s: &str, n: usize| -> usize { let mut n = n.min(s.len()); while !s.is_char_boundary(n) { n -= 1; } n };
        let (t, x) = (&tag.as_bytes()[..cut(tag, 80)], &text.as_bytes()[..cut(text, 4000)]);
        let n = HEAD + t.len() + x.len();
        let mut i = self.head as usize % CAP;
        // no record goes around the corner: the rest up to it becomes one without contents
        let skip = if CAP - i < n { CAP - i } else { 0 };
        while self.tail < self.head && self.head + (skip + n) as u64 - self.tail > CAP as u64 { self.tail += self.len_at(self.tail) as u64; }
        if self.b.is_empty() { self.b = Vec::with_capacity(CAP); }
        if skip > 0 { if skip >= HEAD { self.room(i + HEAD); self.b[i..i + 4].copy_from_slice(&(skip as u32).to_le_bytes()); self.b[i + 16] = 0; } self.head += skip as u64; i = 0; }
        self.room(i + n);
        let b = &mut self.b[i..i + n];
        b[..4].copy_from_slice(&(n as u32).to_le_bytes());
        b[4..12].copy_from_slice(&ms.to_le_bytes());
        b[12..16].copy_from_slice(&tid.to_le_bytes());
        b[16] = prio as u8;
        b[17] = t.len() as u8;
        b[HEAD..HEAD + t.len()].copy_from_slice(t);
        b[HEAD + t.len()..].copy_from_slice(x);
        self.head += n as u64;
    }
    fn room(&mut self, e: usize) { if self.b.len() < e { self.b.resize(e, 0); } }
    /// The record at a place and where the next one is; None at the end. A place that is not there any more means the oldest.
    pub fn at(&self, at: u64) -> Option<(u64, Option<Line>)> {
        let at = at.max(self.tail);
        if at >= self.head { return None; }
        let (i, n) = (at as usize % CAP, self.len_at(at));
        if CAP - i < HEAD || self.b[i + 16] == 0 { return Some((at + n as u64, None)); }
        let b = &self.b[i..i + n];
        let k = HEAD + b[17] as usize;
        Some((at + n as u64, Some(Line { ms: i64::from_le_bytes(b[4..12].try_into().unwrap()), tid: u32::from_le_bytes(b[12..16].try_into().unwrap()), prio: b[16], tag: String::from_utf8_lossy(&b[HEAD..k]).into_owned(), text: String::from_utf8_lossy(&b[k..]).into_owned() })))
    }
    pub fn clear(&mut self) { self.tail = self.head; }
    pub fn used(&self) -> u64 { self.head - self.tail }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn goes_around() {
        let mut r = Ring::default();
        for i in 0..20_000i64 { r.add(i, 7, 4, "tag", &"x".repeat(i as usize % 700)); assert!(r.used() <= CAP as u64); }
        let (mut at, mut v) = (0, vec![]);
        while let Some((n, l)) = r.at(at) { if let Some(l) = l { assert_eq!((l.text.len(), l.tag.as_str(), l.tid), (l.ms as usize % 700, "tag", 7)); v.push(l.ms); } at = n; }
        assert!(v.len() > 500 && *v.last().unwrap() == 19_999 && v.windows(2).all(|w| w[1] == w[0] + 1));
    }
}
