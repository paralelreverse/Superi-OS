//! Files and settings had other names in older versions. Who starts this one with the folder of such a version finds his settings, accounts, contacts and
//! messages again: at the first start of the device they get the names of today, before anybody opens them.

/// In data/system: the name from before, and that of today
const FILES: &str = "setelan prefs akun-aplikasi app-accounts benih seed peran roles tolak refusals wajah faces lampiran parts tautan schemes \
    kontak.db contacts.db kalender.db calendar.db panggilan.db calls.db terblokir.db blocked.db pesan.db messages.db";
/// In the settings: what stands in front of "=" or of the dot before an app, or a whole line
const KEYS: &str = "aman safe inti cores langsung straight tahu told-full ringan told-lighter pecah told-sharper tajam sharp berat heavy berat-baterai heavy-battery \
    penuh full latar background putar rotate bahasa languages zona zone tempat place web=selalu web=always web=mati web=off";
/// How names begin or end that nobody needs any more: what the device learns again by itself, and what was not finished
const GONE: &str = "panas tempat kode- fakta- tautan.s .baru";

fn today(list: &'static str, old: &str) -> Option<&'static str> { let mut w = list.split_whitespace(); while let (Some(a), Some(b)) = (w.next(), w.next()) { if a == old { return Some(b); } } None }
/// A line name=value for each. What is not known here stays as it is.
fn settings(s: &str) -> String {
    s.lines().map(|l| {
        let n = &l[..l.find(['.', '=']).unwrap_or(l.len())];
        match today(KEYS, l) { Some(l) => format!("{l}\n"), None => format!("{}{}\n", today(KEYS, n).unwrap_or(n), &l[n.len()..]) }
    }).collect()
}

pub fn adopt(data: &str) {
    let list = |d: &str| std::fs::read_dir(format!("{data}/data/{d}")).map_or(vec![], |l| l.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect::<Vec<_>>());
    let l = list("system");
    for (n, p) in l.iter().chain(&list("cache")) { if GONE.split(' ').any(|x| n.starts_with(x) || n.ends_with(x)) { let _ = std::fs::remove_file(p); } }
    // somebody may look at a file just now (a scanner for viruses): a moment later he does not
    let mut waits = 8;
    let mut name = |a: &std::path::Path, b: &std::path::Path| loop {
        match std::fs::rename(a, b) { Ok(()) => return true, Err(_) if waits > 0 => { waits -= 1; std::thread::sleep(std::time::Duration::from_millis(60)); } Err(e) => { eprintln!("{} keeps its old name: {e}", a.display()); return false; } }
    };
    let mut done = vec![];
    for (n, p) in &l {
        let Some(new) = today(FILES, n) else { continue };
        let to = p.with_file_name(new);
        // who went back to the older version for a while has both: what this one has written stays
        if to.exists() { continue; }
        let ok = if new == "prefs" {
            let half = p.with_file_name("prefs.new");
            std::fs::read(p).and_then(|b| std::fs::write(&half, settings(&String::from_utf8_lossy(&b)))).is_ok() && name(&half, &to) && std::fs::remove_file(p).is_ok()
        } else {
            // what a database has not finished comes before it: without that it is damaged
            if n.ends_with(".db") { for x in ["-journal", "-wal", "-shm"] { let a = p.with_file_name(format!("{n}{x}")); if a.exists() { name(&a, &p.with_file_name(format!("{new}{x}"))); } } }
            name(p, &to)
        };
        if ok { done.push(new); }
    }
    if !done.is_empty() { eprintln!("from an older version: {}", done.join(", ")); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_folder_of_an_older_version() {
        let d = std::env::temp_dir().join(format!("tinydroid-old-{}", std::process::id()));
        let (sys, cache) = (d.join("data/system"), d.join("data/cache"));
        let names = |p: &std::path::Path| { let mut l: Vec<String> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect(); l.sort(); l.join(" ") };
        let text = |n: &str| std::fs::read_to_string(sys.join(n)).unwrap();
        for w in [FILES, KEYS] { assert_eq!(w.split_whitespace().count() % 2, 0); }
        std::fs::create_dir_all(&cache).unwrap();
        // each file says what it was called. Messages are there already, from this version
        for x in "wajah/7 lampiran/5".split(' ') { let p = sys.join(x); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, x).unwrap(); }
        for x in "akun akun-aplikasi benih kontak.db kontak.db-journal pesan.db pesan.db-journal messages.db panas tempat-00000001 kode-android.0 kode-00000001.0.baru grants".split(' ') { std::fs::write(sys.join(x), x).unwrap(); }
        for x in "fakta-1.idx facts-1.idx classes-1.idx".split(' ') { std::fs::write(cache.join(x), x).unwrap(); }
        let was = "aman=1 bahasa=id-ID,en-US berat-baterai.a.b=900 game=on google=1 penuh.a.b=1 tahu=1 tempat=id-ID tempat.a.b=en-US web=selalu ";
        std::fs::write(sys.join(FILES.split(' ').next().unwrap()), was.replace(' ', "\n")).unwrap();
        for _ in 0..2 {
            adopt(d.to_str().unwrap());
            assert_eq!(names(&sys), "akun app-accounts contacts.db contacts.db-journal faces grants messages.db parts pesan.db pesan.db-journal prefs seed");
            assert_eq!(names(&cache), "classes-1.idx facts-1.idx");
        }
        assert_eq!(text("prefs").replace('\n', " "), "safe=1 languages=id-ID,en-US heavy-battery.a.b=900 game=on google=1 full.a.b=1 told-full=1 place=id-ID place.a.b=en-US web=always ");
        let had = ["app-accounts", "seed", "contacts.db", "contacts.db-journal", "messages.db", "faces/7", "parts/5"].map(text).join(" ");
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(had, "akun-aplikasi benih kontak.db kontak.db-journal messages.db wajah/7 lampiran/5");
    }
}
