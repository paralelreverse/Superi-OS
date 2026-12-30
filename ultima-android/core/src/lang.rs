//! What people read, in their language. English stands in the code and is what the others are found by: `tr!("Install {0}?", name)` in Rust, `tr("Install {0}?", name)` in Java and
//! in the page of `--serve`. Every other language is a file in `lang/` (id.txt says how one looks), and `build.rs` puts all that are there into the program. They are only read when
//! a text is asked for, so a language that nobody uses costs no memory, and English costs nothing at all.
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
// const FILES: &[(&str, &str)], the name and what is in it
include!(concat!(env!("OUT_DIR"), "/lang.rs"));
/// Which of the files it is; none of them: English
static NOW: AtomicUsize = AtomicUsize::new(usize::MAX);

/// From now on in the first of these languages (`id-ID,en-US`) that there are texts in. A file for a country (`pt-BR`) comes before the one for the whole language (`pt`).
pub fn speak(tags: &str) {
    let of = |tag: &str| (0..FILES.len()).filter(|i| FILES[*i].0.split('-').all(|p| tag.split('-').any(|t| t == p))).max_by_key(|i| FILES[*i].0.len());
    NOW.store(tags.split(',').find_map(|t| if t.split('-').next() == Some("en") { Some(usize::MAX) } else { of(t) }).unwrap_or(usize::MAX), Relaxed);
}
/// The language of the texts, as pages and programs name it
pub fn name() -> &'static str { FILES.get(NOW.load(Relaxed)).map_or("en", |f| f.0) }
/// A text in the language of the device, or as it is if nobody has translated it. Takes nothing from the heap: the last words of a program that has broken it are found here, too.
pub fn find(en: &str) -> &str { FILES.get(NOW.load(Relaxed)).and_then(|f| seek(f.1, en)).unwrap_or(en) }
fn seek(file: &'static str, en: &str) -> Option<&'static str> {
    let mut l = file.lines().filter(|l| !l.is_empty() && !l.starts_with('#'));
    while let (Some(a), Some(b)) = (l.next(), l.next()) { if a == en { return Some(b); } }
    None
}
/// A page with texts in it: `[[Cancel]]`, and `[[en]]` for the name of the language. (They may stand between quotes, so no translation of one has a quote, a `<` or a `&` in it: tests/lang.py)
pub fn page(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    for (i, p) in t.split("[[").enumerate() {
        match p.split_once("]]") { Some((w, rest)) if i > 0 => { s.push_str(if w == "en" { name() } else { find(w) }); s.push_str(rest); } _ => s.push_str(p) }
    }
    s
}
/// Puts `with` into the places of a text: `{0}` is the first of them, `{0|file|files}` the word that goes with the number which is the first of them.
pub fn fill(t: &str, with: &[&str]) -> String {
    let mut s = String::with_capacity(t.len() + with.iter().map(|w| w.len()).sum::<usize>());
    let mut rest = t;
    while let Some((a, b)) = rest.split_once('{') {
        let (p, b) = b.split_once('}').unwrap_or((b, ""));
        let mut p = p.split('|');
        let v = p.next().and_then(|n| n.parse::<usize>().ok()).and_then(|n| with.get(n)).copied().unwrap_or("");
        let words: Vec<&str> = p.collect();
        s.push_str(a);
        s.push_str(match words.last() { Some(last) => words.get(form(find("plurals"), v)).unwrap_or(last), None => v });
        rest = b;
    }
    s.push_str(rest);
    s
}
/// Which word goes with a number. The rule of a language is a translation of `plurals` and has a part for every word but the last, with `|` between them: `1` is this number, `*1` every
/// one that ends so, `-*11` takes these out again. Without a rule it is that of English: one, and all others.
fn form(rule: &str, n: &str) -> usize {
    let rule = if rule == "plurals" { "1" } else { rule };
    let is = |w: &str| w.strip_prefix('*').map_or(n == w, |end| n.ends_with(end));
    rule.split('|').position(|r| r.split_whitespace().any(is) && !r.split_whitespace().filter_map(|w| w.strip_prefix('-')).any(is)).unwrap_or(usize::MAX)
}
/// A text that people read: `tr!("Cancel")` is a &str, `tr!("Install {0}?", name)` a String
#[macro_export]
macro_rules! tr {
    ($t:literal) => { $crate::lang::find($t) };
    ($t:literal, $($a:expr),+ $(,)?) => { $crate::lang::fill($crate::lang::find($t), &[$(&$a.to_string()),+]) };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places_are_filled_in_any_order() {
        assert_eq!(fill("Copy {0} to {1}", &["a", "b"]), "Copy a to b");
        assert_eq!(fill("{1}: {0}{0}", &["a", "b"]), "b: aa");
        // what is put in is not looked at again, and a place nobody has filled is empty
        assert_eq!(fill("{0}, {1}.", &["{1}"]), "{1}, .");
        assert_eq!(fill("", &[]), "");
        assert_eq!(fill("100 % {", &[]), "100 % ");
    }
    #[test]
    fn words_go_with_numbers() {
        for (n, s) in [("0", "0 files"), ("1", "1 file"), ("2", "2 files"), ("11", "11 files"), ("21", "21 files")] { assert_eq!(fill("{0} {0|file|files}", &[n]), s); }
        // Russian has three
        let r = "*1 -*11 | *2 *3 *4 -*12 -*13 -*14";
        for (n, k) in [("1", 0), ("21", 0), ("101", 0), ("11", usize::MAX), ("111", usize::MAX), ("2", 1), ("34", 1), ("12", usize::MAX), ("5", usize::MAX), ("0", usize::MAX)] { assert_eq!(form(r, n), k, "{n}"); }
    }
    #[test]
    fn a_file_has_pairs_of_lines() {
        let f = "# about this file\n\nOpen\nBuka\n\n# a comment\nClose\r\nTutup\r\n\n";
        assert_eq!(seek(f, "Open"), Some("Buka"));
        assert_eq!(seek(f, "Close"), Some("Tutup"));
        // a translation is no text that can be asked for
        assert_eq!(seek(f, "Buka"), None);
        assert_eq!(seek(f, "Clos"), None);
    }
    #[test]
    fn the_first_language_there_is() {
        // (this test alone changes the language of the process)
        for (tags, is) in [("id-ID", "id"), ("id", "id"), ("jv-ID,id-ID,en-US", "id"), ("en-ID,id-ID", "en"), ("en", "en"), ("xx-ID", "en"), ("", "en"), ("xx,id", "id")] {
            speak(tags);
            assert_eq!(name(), is, "{tags}");
            let cancel = if is == "id" { "Batal" } else { "Cancel" };
            assert_eq!(tr!("Cancel"), cancel);
            assert_eq!(page("<a lang=\"[[en]]\" title=\"[[Cancel]]\">[[Cancel]]</a> x[y[0]] = 1"), format!("<a lang=\"{is}\" title=\"{cancel}\">{cancel}</a> x[y[0]] = 1"));
        }
        speak("id");
        assert_eq!(find("Nobody has translated this"), "Nobody has translated this");
        speak("en");
    }
}
