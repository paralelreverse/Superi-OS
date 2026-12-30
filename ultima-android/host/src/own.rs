//! The Java side of Tinydroid and its home screen lie in the image beside the program, but they belong to one version of it: with
//! those of another one, what is new in either of them ends in "no method ...". Who copies his old folder over a new one has
//! exactly that. So a program that is given away has these files inside of itself (tools/dist*.sh) and puts them back.
use tinydroid_core::zip::Zip;
static OWN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/own.zip"));
/// The last one: what android.icu.text.Transliterator knows, which older images do not have (java/icu: ICU 66.1, Unicode license)
const FILES: [&str; 3] = ["system/framework/tinydroid.dex", "system/app/home.apk", "apex/com.android.i18n/etc/icu/translit66l.dat"];
/// What Periksa.cmd tries out: the test apps of another version would look for what this one does not have, and the other way round
const CHECK: &[&str] = if cfg!(windows) { &["system/etc/check/suite.apk", "system/etc/check/hello.apk", "system/etc/check/suite.sig"] } else { &[] };
/// The version it was of, if it had to be put right: for the log
pub static WAS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// Says which version the image is of, for a glance at each start
const STAMP: &str = "system/etc/tinydroid.version";
fn stamp() -> String { format!("{} {:016x}\n", env!("CARGO_PKG_VERSION"), OWN.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))) }
/// None: all is as it has to be. Otherwise which version the image was of, and whether it could be put right.
pub fn mend(sys: &str) -> Option<(String, Result<(), String>)> {
    if OWN.is_empty() { return None; }
    let (at, now) = (format!("{sys}/{STAMP}"), stamp());
    let was = crate::disk::text(&at).unwrap_or_default();
    if was == now { return None; }
    let put = || -> Result<(), String> {
        let z = Zip::parse(OWN, "own.zip").ok_or("own.zip")?;
        // no stamp until all of it is there. The first name is that of older versions: who goes back to one of them needs its files again
        for n in "tinydroid.versi tinydroid.version".split(' ') { let _ = std::fs::remove_file(format!("{sys}/system/etc/{n}")); }
        for f in FILES.iter().chain(CHECK) {
            let b = z.read(f).ok_or(*f)?;
            let p = format!("{sys}/{f}");
            if let Some((d, _)) = p.rsplit_once('/') { let _ = std::fs::create_dir_all(d); }
            if crate::disk::read(&p).is_ok_and(|o| o == *b) { continue; }
            let t = format!("{p}.new");
            std::fs::write(&t, &b).and_then(|_| std::fs::rename(&t, &p)).map_err(|e| { let _ = std::fs::remove_file(&t); format!("{p}: {e}") })?;
        }
        std::fs::write(&at, &now).map_err(|e| format!("{at}: {e}"))
    };
    let r = put();
    #[cfg(windows)]
    if r.is_ok() { check(); }
    Some((was.split(' ').next().filter(|v| !v.is_empty()).unwrap_or("unknown").to_string(), r))
}
/// Who updates puts the new program into the old folder, and nothing else. The Periksa.cmd that is there knows the old one by its name, and an older version may have called it something else.
#[cfg(windows)]
fn check() {
    let Some(p) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("Periksa.cmd"))) else { return };
    let _ = std::fs::rename(p.with_file_name("Periksa").with_extension("cmd"), &p);
    let now = include_str!("../win/Periksa.cmd").replace('\n', "\r\n");
    if std::fs::read_to_string(&p).is_ok_and(|was| was != now) { let _ = std::fs::write(&p, now); }
}
