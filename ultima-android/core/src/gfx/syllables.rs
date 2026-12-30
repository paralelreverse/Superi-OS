//! Finds syllables. What one looks like is written as a pattern, a letter for each kind of sign; ( ) | * + ? mean what they always do.
//! The longest pattern that fits counts, and of several as long as each other the first one.
use std::collections::HashMap;

enum Step { Sign(u8), Any, Both(usize, usize), Go(usize), End(u8) }
/// Patterns as a machine. Which steps can be under way at a time is worked out when it first happens, and kept.
pub struct Machine { steps: Vec<Step>, start: usize, /* sets of steps, and the pattern that ends in them */ sets: Vec<(Vec<usize>, Option<u8>)>, seen: HashMap<Vec<usize>, usize>, next: HashMap<(usize, u8), usize> }
impl Machine {
    /// `names`: which kind each letter stands for; "." in a pattern is any of them
    pub fn new(names: &[(char, u8)], patterns: &[&str]) -> Machine {
        let mut m = Machine { steps: vec![], start: 0, sets: vec![], seen: HashMap::new(), next: HashMap::new() };
        let mut starts = vec![];
        for (i, p) in patterns.iter().enumerate() {
            let p: Vec<char> = p.chars().filter(|c| *c != ' ').collect();
            let end = m.add(Step::End(i as u8));
            let mut at = 0;
            starts.push(m.choice(&p, &mut at, end, names));
        }
        m.start = starts.into_iter().rev().reduce(|b, a| m.add(Step::Both(a, b))).unwrap();
        let s = m.close(vec![m.start]);
        m.set(s);
        m
    }
    fn add(&mut self, s: Step) -> usize { self.steps.push(s); self.steps.len() - 1 }
    /// Steps are made from the end to the beginning: `then` is what follows. So a piece is read twice if it can come again.
    fn choice(&mut self, p: &[char], at: &mut usize, then: usize, n: &[(char, u8)]) -> usize {
        let mut all = vec![];
        loop {
            // the pieces one behind the other
            let mut pieces = vec![];
            while *at < p.len() && p[*at] != '|' && p[*at] != ')' {
                let a = *at;
                if p[a] == '(' { let mut deep = 0; loop { match p[*at] { '(' => deep += 1, ')' => deep -= 1, _ => {} } *at += 1; if deep == 0 { break; } } } else { *at += 1; }
                let e = *at;
                let how = if *at < p.len() && matches!(p[*at], '*' | '+' | '?') { *at += 1; p[e] } else { ' ' };
                pieces.push((a, e, how));
            }
            let mut next = then;
            for (a, e, how) in pieces.into_iter().rev() { next = self.piece(&p[a..e], how, next, n); }
            all.push(next);
            if *at < p.len() && p[*at] == '|' { *at += 1; } else { break; }
        }
        all.into_iter().rev().reduce(|b, a| self.add(Step::Both(a, b))).unwrap()
    }
    fn piece(&mut self, p: &[char], how: char, then: usize, n: &[(char, u8)]) -> usize {
        let one = |m: &mut Machine, then: usize| -> usize {
            if p[0] == '(' { return m.choice(&p[1..p.len() - 1], &mut 0, then, n); }
            if p[0] == '.' { m.add(Step::Any); } else { let k = n.iter().find(|x| x.0 == p[0]).unwrap_or_else(|| panic!("no sign {}", p[0])).1; m.add(Step::Sign(k)); }
            // a sign is followed by the step behind it in the list
            m.add(Step::Go(then)) - 1
        };
        match how {
            '?' => { let a = one(self, then); self.add(Step::Both(a, then)) }
            '*' | '+' => { let again = self.add(Step::Go(then)); let a = one(self, again); self.steps[again] = Step::Both(a, then); if how == '*' { again } else { a } }
            _ => one(self, then),
        }
    }
    /// All steps that are reached without a sign
    fn close(&self, mut todo: Vec<usize>) -> Vec<usize> {
        let mut v = vec![];
        let mut been = vec![false; self.steps.len()];
        while let Some(s) = todo.pop() { if std::mem::replace(&mut been[s], true) { continue; } match self.steps[s] { Step::Both(a, b) => todo.extend([a, b]), Step::Go(a) => todo.push(a), _ => v.push(s) } }
        v.sort_unstable();
        v
    }
    fn set(&mut self, s: Vec<usize>) -> usize {
        if let Some(i) = self.seen.get(&s) { return *i; }
        let end = s.iter().filter_map(|x| if let Step::End(k) = self.steps[*x] { Some(k) } else { None }).min();
        self.sets.push((s.clone(), end));
        self.seen.insert(s, self.sets.len() - 1);
        self.sets.len() - 1
    }
    /// The syllable that begins with these signs: how many of them, and the number of the pattern
    pub fn first(&mut self, signs: impl Iterator<Item = u8>) -> (usize, u8) {
        let (mut now, mut best) = (0, (0, 0));
        for (i, k) in signs.enumerate() {
            now = match self.next.get(&(now, k)) { Some(x) => *x, None => {
                let to: Vec<usize> = self.sets[now].0.iter().filter(|s| match self.steps[**s] { Step::Sign(x) => x == k, Step::Any => true, _ => false }).map(|s| s + 1).collect();
                let to = self.close(to);
                let to = self.set(to);
                self.next.insert((now, k), to);
                to
            } };
            if self.sets[now].0.is_empty() { break; }
            if let Some(p) = self.sets[now].1 { best = (i + 1, p); }
        }
        best
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn longest() {
        let mut m = Machine::new(&[('a', 1), ('b', 2), ('c', 3)], &["a (b | c)* b", "a+", "(b a?)+ c?", "."]);
        let mut f = |s: &[u8]| m.first(s.iter().copied());
        assert_eq!([f(&[1, 3, 2, 3]), f(&[1, 1, 2]), f(&[2, 2, 1, 3, 3]), f(&[3, 1]), f(&[1]), f(&[9])], [(3, 0), (2, 1), (4, 2), (1, 3), (1, 1), (1, 3)]);
    }
}
