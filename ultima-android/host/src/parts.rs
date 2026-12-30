//! Apps that come in several pieces: archives (.xapk, .apks, .apkm, .zip) and folders with base.apk and split_*.apk.
//! What is in them is the business of java/tinydroid/Bundles.java; here it is only about recognising them.
use std::io::{Read, Seek, SeekFrom};

/// Is this an archive with an app in it?
pub fn archive(p: &std::path::Path) -> bool {
    let e = p.extension().map_or(String::new(), |x| x.to_string_lossy().to_lowercase());
    match e.as_str() { "xapk" | "apks" | "apkm" => !p.is_dir(), "zip" => zipped(p).unwrap_or(false), _ => false }
}
/// Does the list of what is in a .zip name an APK, and is it none itself?
fn zipped(p: &std::path::Path) -> Option<bool> {
    let mut f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    let mut read = |at: u64, n: u64| -> Option<Vec<u8>> { let mut b = vec![0; n as usize]; f.seek(SeekFrom::Start(at)).ok()?; f.read_exact(&mut b).ok()?; Some(b) };
    let int = |b: &[u8], n: usize| b.iter().take(n).rev().fold(0u64, |x, y| x << 8 | *y as u64);
    let n = len.min(65535 + 42);
    let b = read(len - n, n)?;
    let e = (0..b.len().checked_sub(21)?).rev().find(|&i| b[i..].starts_with(b"PK\x05\x06"))?;
    let (mut size, mut at) = (int(&b[e + 12..], 4), int(&b[e + 16..], 4));
    // more than 4 GB: the numbers are somewhere else
    if e >= 20 && b[e - 20..].starts_with(b"PK\x06\x07") { let z = read(int(&b[e - 12..], 8), 56)?; size = int(&z[40..], 8); at = int(&z[48..], 8); }
    let d = read(at, if size > 32 << 20 { return None } else { size })?;
    let (mut o, mut some) = (0, false);
    while o + 46 <= d.len() && d[o..].starts_with(b"PK\x01\x02") {
        let n = int(&d[o + 28..], 2) as usize;
        let name = d.get(o + 46..o + 46 + n)?;
        if name == b"AndroidManifest.xml" { return Some(false); }
        some |= name.to_ascii_lowercase().ends_with(b".apk");
        o += 46 + n + int(&d[o + 30..], 2) as usize + int(&d[o + 32..], 2) as usize;
    }
    Some(some)
}
/// What a file or folder on the command line becomes in the device: (guest path, path here), the app first. `first`: its name.
pub fn lend(host: &str, first: &str) -> Vec<(String, String)> {
    let p = std::path::Path::new(host);
    let ext = p.extension().map_or(String::new(), |x| x.to_string_lossy().to_lowercase());
    if p.is_dir() {
        // the data of a game may lie next to its APKs: main.<version>.<package>.obb
        let mut v = vec![(format!("/data/app/{first}"), host.to_string())];
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(k) = n.strip_suffix(".obb").and_then(|x| x.splitn(3, '.').nth(2)) { v.push((format!("/storage/emulated/0/Android/obb/{k}/{n}"), e.path().to_string_lossy().into_owned())); }
        }
        return v;
    }
    vec![(format!("/data/app/{first}.{}", if archive(p) { ext.as_str() } else { "apk" }), host.to_string())]
}
