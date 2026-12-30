// Parts follow ICU (Unicode License), see NOTICE
//! What java.text, java.util and libcore ask ICU for: names of days and months, patterns, signs of numbers, currencies, time zones
//! of every language. The answers are read out of ICU's data file (bundle.rs) when somebody asks; nothing is kept here.
use super::bundle::*;
use super::dates;
use crate::heap::Ref;
use crate::vm::*;

/// A language tag such as zh-Hant-TW-u-nu-hanidec, or ICU's zh_Hant_TW
#[derive(Default, Clone)]
pub struct Tag { pub lang: String, pub script: String, pub region: String, pub variant: String, keys: Vec<(String, String)> }
impl Tag {
    pub fn parse(t: &str) -> Tag {
        let mut o = Tag::default();
        let mut p = t.split(['-', '_']);
        o.lang = match p.next().unwrap_or("").to_ascii_lowercase().as_str() { "in" => "id".into(), "iw" => "he".into(), "ji" => "yi".into(), "und" | "root" => String::new(), l => l.to_string() };
        let mut ext = '\0';
        for x in p {
            let letters = x.bytes().all(|c| c.is_ascii_alphabetic());
            if x.len() == 1 && ext != 'x' { ext = x.chars().next().unwrap().to_ascii_lowercase(); continue; }
            match (ext, x.len()) {
                ('u', 2) => o.keys.push((x.to_ascii_lowercase(), String::new())),
                ('u', _) => if let Some(k) = o.keys.last_mut() { if !k.1.is_empty() { k.1.push('-'); } k.1 += &x.to_ascii_lowercase(); },
                ('\0', 4) if letters && o.script.is_empty() && o.region.is_empty() => o.script = x[..1].to_ascii_uppercase() + &x[1..].to_ascii_lowercase(),
                ('\0', 2 | 3) if o.region.is_empty() && o.variant.is_empty() && (letters && x.len() == 2 || x.bytes().all(|c| c.is_ascii_digit())) => o.region = x.to_ascii_uppercase(),
                ('\0', 4..) => { if !o.variant.is_empty() { o.variant.push('_'); } o.variant += &x.to_ascii_uppercase(); }
                _ => {}
            }
        }
        if o.key("va") == Some("posix") { o.variant = "POSIX".into(); }
        o
    }
    pub fn key(&self, k: &str) -> Option<&str> { self.keys.iter().find(|x| x.0 == k).map(|x| x.1.as_str()) }
    /// The name of its bundles
    pub fn id(&self) -> String {
        let mut s = self.lang.clone();
        for x in [&self.script, &self.region] { if !x.is_empty() { s.push('_'); s += x; } }
        if !self.variant.is_empty() { s += if self.region.is_empty() { "__" } else { "_" }; s += &self.variant; }
        s
    }
    /// Language, script and region, with what is most likely where something was not said
    pub fn likely(&self, d: Data) -> (String, String, String) {
        let l = if self.lang.is_empty() { "und" } else { &self.lang };
        let all = plain(d, "likelySubtags");
        let ask = |k: String| all.and_then(|a| a.get(&k)).and_then(|n| n.text());
        let (s, r) = (&self.script, &self.region);
        let found = if !s.is_empty() && !r.is_empty() { ask(format!("{l}_{s}_{r}")) } else { None }
            .or_else(|| if s.is_empty() { None } else { ask(format!("{l}_{s}")) }).or_else(|| if r.is_empty() { None } else { ask(format!("{l}_{r}")) })
            .or_else(|| ask(l.into())).or_else(|| if s.is_empty() { None } else { ask(format!("und_{s}")) }).unwrap_or_default();
        let t = Tag::parse(&found);
        let or = |a: &String, b: String| if a.is_empty() { b } else { a.clone() };
        (or(&self.lang, t.lang), or(s, t.script), or(r, t.region))
    }
    /// The region whose customs count
    fn place(&self, d: Data) -> String {
        if let Some(r) = self.key("rg").filter(|r| r.len() >= 4) { return r[..r.len() - 4].to_ascii_uppercase(); }
        if self.region.is_empty() { self.likely(d).2 } else { self.region.clone() }
    }
    /// The calendar in use there, as ICU calls it
    pub fn calendar(&self, d: Data) -> String {
        if let Some(c) = self.key("ca").filter(|c| !c.is_empty()) { return match c { "gregory" => "gregorian", "islamicc" => "islamic-civil", "ethioaa" => "ethiopic-amete-alem", c => c }.into(); }
        let p = plain(d, "supplementalData").and_then(|s| s.get("calendarPreferenceData"));
        p.and_then(|p| p.get(&self.place(d)).or_else(|| p.get("001"))).and_then(|n| n.first()).unwrap_or_else(|| "gregorian".into())
    }
    /// First day of the week (1 is Sunday), and how many days its first week has at least
    fn week(&self, d: Data) -> (i32, i32) {
        let w = plain(d, "supplementalData").and_then(|s| s.get("weekData"));
        let n = w.and_then(|w| w.get(&self.place(d)).or_else(|| w.get("001")));
        let at = |i| n.and_then(|n| n.b.int_at(n.r, i)).unwrap_or(1);
        (at(0), at(1))
    }
}
/// The digits of a language, and the signs that go with them
pub struct Digits { name: String, zero: char }
impl Digits {
    pub fn of(d: Data, t: &Tag, c: &Chain) -> Digits {
        let all = plain(d, "numberingSystems").and_then(|n| n.get("numberingSystems"));
        let usual = || c.text("NumberElements/default").unwrap_or_else(|| "latn".into());
        let name = match t.key("nu") {
            None => usual(),
            Some(k @ ("native" | "traditional" | "finance")) => c.text(&format!("NumberElements/{k}")).or_else(|| if k == "traditional" { c.text("NumberElements/native") } else { None }).unwrap_or_else(usual),
            Some(k) => if all.map_or(false, |a| a.get(k).is_some()) { k.into() } else { usual() },
        };
        // digits only: some old systems are letters with rules
        let n = all.and_then(|a| a.get(&name)).filter(|n| n.get("algorithmic").and_then(|x| x.b.int(x.r)) == Some(0) && n.get("radix").and_then(|x| x.b.int(x.r)) == Some(10));
        match n.and_then(|n| n.get("desc")).and_then(|x| x.text()).and_then(|s| s.chars().next()) { Some(zero) => Digits { name, zero }, None => Digits { name: "latn".into(), zero: '0' } }
    }
    fn either(&self, c: &Chain, what: &str) -> Option<String> { c.text(&format!("NumberElements/{}/{what}", self.name)).or_else(|| c.text(&format!("NumberElements/latn/{what}"))) }
    pub fn symbol(&self, c: &Chain, k: &str) -> String { self.either(c, &format!("symbols/{k}")).unwrap_or_default() }
}
/// The currency of a region today: None if there is none
pub fn money(d: Data, region: &str) -> Option<String> {
    let c = plain(d, "curr/supplementalData")?.get("CurrencyMap")?.get(region)?;
    let Some(n) = c.nth(0) else { return Some("XXX".into()) };
    if n.get("to").is_some() { return None; }
    Some(n.get("id").and_then(|i| i.text()).filter(|s| !s.is_empty()).unwrap_or_else(|| "XXX".into()))
}
/// How many digits a currency has behind the point
fn cents(d: Data, code: &str) -> usize { let m = plain(d, "curr/supplementalData").and_then(|s| s.get("CurrencyMeta")); m.and_then(|m| m.get(code).or_else(|| m.get("DEFAULT"))).and_then(|n| n.b.int_at(n.r, 0)).unwrap_or(2) as usize }
/// The first letter as a capital, the others as they are
fn title(s: &str, lang: &str) -> String {
    let Some(c) = s.chars().next() else { return String::new() };
    let rest = &s[c.len_utf8()..];
    if c == 'i' && matches!(lang, "tr" | "az") { return format!("\u{130}{rest}"); }
    if c == 'i' && lang == "nl" && rest.starts_with('j') { return format!("IJ{}", &rest[1..]); }
    format!("{}{rest}", char::from_u32(crate::uchar::title(c as u32)).unwrap_or(c))
}

/// Names of a zone: long and short, standard and summer; None where the language has none
struct Zones { names: Chain, types: Option<Node>, metas: Option<Node>, /* all there are, and which of them is only another name */ list: Option<Node>, now: String }
impl Zones {
    fn new(d: Data, t: &Tag, other: &str, ms: i64) -> Zones { Zones { names: Chain::open(d, "zone/", &t.id(), other), types: plain(d, "timezoneTypes"), metas: plain(d, "metaZones"), list: plain(d, "zoneinfo64"), now: stamp(ms) } }
    /// The name of a zone that stands for all of its names
    fn main(&self, id: &str) -> String {
        let of = |t: &str, id: &str| self.types.and_then(|n| n.get(t)).and_then(|n| n.get("timezone")).and_then(|n| n.get(&id.replace('/', ":")));
        let alias = |id: &str| of("typeAlias", id).and_then(|n| n.text());
        if of("typeMap", id).is_some() { return id.into(); }
        if let Some(a) = alias(id) { return a; }
        let to = self.list.and_then(|l| {
            let n = l.get("Names")?;
            let (mut a, mut b) = (0, n.len());
            while a < b { let m = (a + b) / 2; match n.nth(m)?.text()?.as_str().cmp(id) { std::cmp::Ordering::Equal => { let z = l.get("Zones")?.nth(m)?; return n.nth(z.b.int(z.r)? as usize)?.text(); } std::cmp::Ordering::Less => a = m + 1, _ => b = m } }
            None
        });
        to.map_or_else(|| id.into(), |t| alias(&t).unwrap_or(t))
    }
    fn name(&self, key: &str, kind: &str) -> Option<Option<String>> {
        let s = self.names.text(&format!("zoneStrings/{key}/{kind}"))?;
        Some((s != "\u{2205}\u{2205}\u{2205}").then_some(s))
    }
    fn all(&self, id: &str) -> [Option<String>; 4] {
        let id = self.main(id).replace('/', ":");
        // zones that go together have names in common; which ones did, changed over the years
        let meta = self.metas.and_then(|m| m.get("metazoneInfo")).and_then(|m| m.get(&id)).and_then(|m| (0..m.len()).filter_map(|i| m.nth(i)).find_map(|e| {
            let at = |i| e.nth(i).and_then(|x| x.text());
            if e.len() < 3 || at(1)?.as_str() <= self.now.as_str() && self.now.as_str() < at(2)?.as_str() { at(0) } else { None }
        }));
        ["ls", "ss", "ld", "sd"].map(|k| self.name(&id, k).or_else(|| self.name(&format!("meta:{}", meta.as_ref()?), k)).flatten().filter(|s| !s.starts_with("GMT")))
    }
}
/// yyyy-MM-dd HH:mm, as the time zones in ICU's data are written
fn stamp(ms: i64) -> String { let d = crate::zone::date(ms.div_euclid(1000)); format!("{:04}-{:02}-{:02} {:02}:{:02}", d[0], d[1], d[2], d[3], d[4]) }

/// As libcore looks for some of it: in zh_Hant_TW, zh_Hant and zh, and what is missing in one of them is not looked for in the parent that ICU gives it
fn above(d: Data, id: &str, other: &str, path: &str) -> Option<Node> {
    let mut n = id;
    loop {
        if let Some(x) = Chain::open(d, "", if n.is_empty() { "root" } else { n }, other).here(path) { return Some(x); }
        if n.is_empty() { return None; }
        n = n.rfind('_').map_or("", |i| n[..i].trim_end_matches('_'));
    }
}
/// Fields of libcore.icu.LocaleData with their values
enum Value { Text(String), Texts(Vec<String>), Sign(u16), Number(i32) }
fn known(d: Data, t: &Tag, other: &str) -> Vec<(&'static str, Value)> {
    use Value::*;
    let mut o = vec![];
    let id = t.id();
    let c = Chain::open(d, "", &id, other);
    let g = |p: &str| c.find(&format!("calendar/gregorian/{p}"));
    let list = |p: &str| g(p).map(|n| n.texts());
    for (i, k) in ["fullTimeFormat", "longTimeFormat", "mediumTimeFormat", "shortTimeFormat", "fullDateFormat", "longDateFormat", "mediumDateFormat", "shortDateFormat"].into_iter().enumerate() { o.push((k, Text(above(d, &id, other, &format!("calendar/gregorian/DateTimePatterns/{i}")).and_then(|n| n.first()).unwrap_or_default()))); }
    for (k, i) in [("yesterday", "-1"), ("today", "0"), ("tomorrow", "1")] { o.push((k, Text(title(&above(d, &id, other, &format!("fields/day/relative/{i}")).and_then(|n| n.text()).unwrap_or_default(), &t.lang)))); }
    let short = above(d, &id, other, "calendar/gregorian/AmPmMarkersNarrow").map_or(vec![], |n| n.texts());
    for (i, k) in ["narrowAm", "narrowPm"].into_iter().enumerate() { o.push((k, Text(short.get(i).cloned().unwrap_or_default()))); }
    let (first, least) = t.week(d);
    o.push(("firstDayOfWeek", Number(first))); o.push(("minimalDaysInFirstWeek", Number(least)));
    o.push(("amPm", Texts(list("AmPmMarkers").unwrap_or_default()))); o.push(("eras", Texts(list("eras/abbreviated").unwrap_or_default())));
    for (what, k) in [("monthNames", ["longMonthNames", "shortMonthNames", "tinyMonthNames", "longStandAloneMonthNames", "shortStandAloneMonthNames", "tinyStandAloneMonthNames"]), ("dayNames", ["longWeekdayNames", "shortWeekdayNames", "tinyWeekdayNames", "longStandAloneWeekdayNames", "shortStandAloneWeekdayNames", "tinyStandAloneWeekdayNames"])] {
        for (i, k) in k.into_iter().enumerate() {
            let v = list(&format!("{what}/{}/{}", if i < 3 { "format" } else { "stand-alone" }, ["wide", "abbreviated", "narrow"][i % 3])).unwrap_or_default();
            // days are counted from 1
            o.push((k, Texts(if what == "dayNames" { std::iter::once(String::new()).chain(v).collect() } else { v })));
        }
    }
    let n = Digits::of(d, t, &c);
    let code = money(d, &t.region);
    // the sign of the currency; some languages write a certain one in another way than all others
    let coin = code.as_ref().and_then(|k| Chain::open(d, "curr/", &id, other).find(&format!("Currencies/{k}")));
    let own = coin.and_then(|n| n.nth(2)).map_or(vec![], |n| n.texts());
    let digits = cents(d, code.as_deref().unwrap_or("XXX"));
    for (k, p) in [("numberPattern", "decimalFormat"), ("currencyPattern", "currencyFormat"), ("percentPattern", "percentFormat")] {
        let mut s = n.either(&c, &format!("patterns/{p}")).unwrap_or_default();
        if k == "currencyPattern" { s = with_cents(own.first().unwrap_or(&s), digits); }
        o.push((k, Text(s)));
    }
    let one = |s: String, or: u16| s.encode_utf16().next().unwrap_or(or);
    let point = n.symbol(&c, "decimal");
    let m = own.get(1).cloned().unwrap_or_else(|| n.symbol(&c, "currencyDecimal"));
    o.push(("monetarySeparator", Sign(one(if m.is_empty() { point.clone() } else { m }, 46))));
    o.push(("decimalSeparator", Sign(one(point, 46)))); o.push(("groupingSeparator", Sign(one(n.symbol(&c, "group"), 44)))); o.push(("zeroDigit", Sign(one(n.zero.into(), 48)))); o.push(("patternSeparator", Sign(59)));
    for (k, s) in [("percent", "percentSign"), ("perMill", "perMille"), ("minusSign", "minusSign"), ("exponentSeparator", "exponential"), ("infinity", "infinity"), ("NaN", "nan")] { o.push((k, Text(n.symbol(&c, s)))); }
    let sign = coin.and_then(|n| n.first()).or_else(|| code.clone());
    o.push(("currencySymbol", Text(sign.filter(|s| s != "XXX").unwrap_or_else(|| "¤".into())))); o.push(("internationalCurrencySymbol", Text(code.unwrap_or_else(|| "XXX".into()))));
    o
}
/// A pattern for money with as many digits behind the point as the currency has
fn with_cents(p: &str, n: usize) -> String { p.replace(".00", &if n == 0 { String::new() } else { format!(".{}", "0".repeat(n)) }) }

/// `l`: languages with commas between them. An image without the file of all others (tools/mkimage.py) has the words and rules of English and Indonesian: who speaks something else gets
/// English there, with the customs of their region.
pub fn spoken(d: Option<Data>, l: &str) -> String {
    let Some(d) = d.filter(|d| !d.whole()) else { return l.into() };
    let mut v: Vec<String> = vec![];
    for t in l.split(',') {
        let g = Tag::parse(t);
        let t = if d.item(&format!("{}.res", g.lang)).is_some() { t.to_string() } else { format!("en-{}", if g.region.is_empty() { "US" } else { &g.region }) };
        if !v.contains(&t) { v.push(t); }
    }
    v.join(",")
}
/// The language of the device, for those that nobody knows
pub fn device(vm: &Vm) -> String { if vm.ext.lang.is_empty() { "en_US".into() } else { vm.ext.lang.clone() } }
pub fn register(n: &mut Nats) {
    n.class("Llibcore/icu/ICU;");
    n.n("initLocaleDataNative", |vm, a| {
        let t = Tag::parse(&vm.str_get(a.r(0)));
        let Some(d) = data(vm) else { return Ok(0) };
        let (o, other): (Ref, _) = (a.r(1), device(vm));
        for (k, v) in known(d, &t, &other) {
            let v = match v { Value::Text(s) => vm.str_new(&s) as u64, Value::Texts(l) => vm.arr_strs(&l) as u64, Value::Sign(c) => c as u64, Value::Number(i) => vm.box_val(b'I', i as u64) as u64 };
            vm.set_field(o, k, v);
        }
        Ok(1)
    });
    n.n("getBestDateTimePatternNative", |vm, a| { let (s, t) = (vm.str_get(a.r(0)), Tag::parse(&vm.str_get(a.r(1)))); let other = device(vm); let p = data(vm).map_or(String::new(), |d| dates::best(d, &s, &t, &other)); Ok(vm.str_new(&p) as u64) });
    n.n("getAvailableLocalesNative", |vm, _| { let l: Vec<String> = data(vm).and_then(|d| plain(d, "res_index")).and_then(|r| r.get("InstalledLocales")).map_or(vec![], |t| (0..t.len()).filter_map(|i| t.name(i).map(|s| s.to_string())).collect()); Ok(vm.arr_strs(&l) as u64) });
    n.n("getCurrencyCode", |vm, a| { let c = vm.str_get(a.r(0)); Ok(match data(vm).and_then(|d| money(d, &c)) { Some(m) => vm.str_new(&m), None => 0 } as u64) });
    n.n("getDefaultLocale", |vm, _| { let s = device(vm); Ok(vm.str_new(&s) as u64) });
    n.n("setDefaultLocale", |vm, a| { let t = Tag::parse(&vm.str_get(a.r(0))).id(); vm.ext.lang = t; Ok(0) });
    n.n("getScript", |vm, a| { let s = Tag::parse(&vm.str_get(a.r(0))).script; Ok(vm.str_new(&s) as u64) });
    n.class("Llibcore/icu/TimeZoneNames;");
    n.n("fillZoneStrings", |vm, a| {
        let t = Tag::parse(&vm.str_get(a.r(0)));
        let (rows, other) = (a.r(1), device(vm));
        let Some(d) = data(vm) else { return Ok(0) };
        let z = Zones::new(d, &t, &other, vm.host.wall_ms());
        for i in 0..vm.heap.len(rows) {
            let row = vm.heap.aget(rows, i);
            let id = vm.str_get(vm.heap.aget(row, 0));
            for (k, s) in z.all(&id).into_iter().enumerate() { if let Some(s) = s { let s = vm.str_new(&s); vm.heap.aset(row, k as u32 + 1, s); } }
        }
        Ok(0)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags() {
        for (t, id) in [("in_ID", "id_ID"), ("zh-Hant-TW", "zh_Hant_TW"), ("und-US", "_US"), ("es-419-u-nu-latn", "es_419"), ("ca-ES-valencia", "ca_ES_VALENCIA"), ("en-US-u-va-posix", "en_US_POSIX"), ("iw", "he"), ("sr-Latn", "sr_Latn")] { assert_eq!(Tag::parse(t).id(), id, "{t}"); }
        let t = Tag::parse("ar-EG-u-ca-islamic-umalqura-nu-latn");
        assert_eq!((t.key("ca"), t.key("nu"), t.key("fw")), (Some("islamic-umalqura"), Some("latn"), None));
        assert_eq!((with_cents("¤#,##0.00;(¤#,##0.00)", 0), with_cents("#,##0.00 ¤", 3)), ("¤#,##0;(¤#,##0)".into(), "#,##0.000 ¤".into()));
        assert_eq!((stamp(0), stamp(1_600_000_000_000), stamp(951_782_400_000)), ("1970-01-01 00:00".into(), "2020-09-13 12:26".into(), "2000-02-29 00:00".into()));
        assert_eq!((title("ontem", "pt"), title("ijs", "nl"), title("iki", "tr")), ("Ontem".into(), "IJs".into(), "İki".into()));
    }
    /// Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn languages_of_an_image() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        let of = |n: &str| -> &'static [u8] { Box::leak(std::fs::read(format!("{p}/apex/com.android.i18n/etc/icu/{n}66l.dat")).unwrap().into_boxed_slice()) };
        let (few, all) = (Data::of(of("icudt"), None), Data::of(of("icudt"), Some(of("world"))));
        for (l, w) in [("de-AT,id-ID,de-AT", "en-AT,id-ID"), ("in-ID,en-ID", "in-ID,en-ID"), ("zh-Hant-TW,ja", "en-TW,en-US")] { assert_eq!((spoken(Some(few), l), spoken(Some(all), l)), (w.to_string(), l.to_string())); }
    }
    /// Prints the same lines as a program with ICU 66 itself, for a comparison: TINYDROID_SYS=<image> TINYDROID_WORLD=<skeletons, or "zones" and time zones, or nothing> TINYDROID_TAGS=<languages, else all>
    #[test]
    fn world() {
        let (Ok(p), Ok(w)) = (std::env::var("TINYDROID_SYS"), std::env::var("TINYDROID_WORLD")) else { return };
        let of = |n: &str| -> &'static [u8] { Box::leak(std::fs::read(format!("{p}/apex/com.android.i18n/etc/icu/{n}66l.dat")).unwrap().into_boxed_slice()) };
        crate::uchar::open(of("icudt"));
        let d = Data::of(of("icudt"), Some(of("world")));
        let l = plain(d, "res_index").unwrap().get("InstalledLocales").unwrap();
        let l: Vec<String> = match std::env::var("TINYDROID_TAGS") { Ok(t) => t.split(' ').map(|x| x.into()).collect(), _ => (0..l.len()).map(|i| l.name(i).unwrap().into()).collect() };
        for n in l {
            let t = Tag::parse(&n);
            if let Some(ids) = w.strip_prefix("zones ") {
                let z = Zones::new(d, &t, "en_US", 1_600_000_000_000);
                for id in ids.split(' ') { println!("{n}\t{id}\t{}", z.all(id).map(|s| s.unwrap_or_else(|| "-".into()) + "|").concat()); }
                continue;
            }
            if !w.is_empty() { for k in w.split(' ') { println!("{n}\t{k}\t{}", dates::best(d, k, &t, "en_US")); } continue; }
            for (k, v) in known(d, &t, "en_US") { println!("{n}\t{k}\t{}", match v { Value::Text(s) => s, Value::Texts(l) => l.join("|"), Value::Sign(c) => String::from_utf16_lossy(&[c]), Value::Number(n) => n.to_string() }); }
        }
    }
}
