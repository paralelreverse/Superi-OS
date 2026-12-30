//! The list of free Android apps for the Store. It comes from F-Droid, which signs it; what cannot work on
//! a PC is left out, and the rest is made small.

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use ultima_security_core::android::{catalog_file, App, Catalog, SOURCE};
use ultima_security_core::validate::is_valid_android_package;

/// F-Droid's certificate. Its fingerprint, 43238D512C1E5EB2D6569F4A3AFBF5523418B82E0A3ED1552770ABB9A9C9CCAB, is
/// published on their site and built into their own app.
const CERTIFICATE: &str = include_str!("f-droid.pem");
/// Our Android is version 11.
const NEWEST_SDK: i64 = 30;

/// What a PC with a window has. An app that insists on anything else of "android.*" is of no use here.
const THERE: [&str; 13] = [
    "android.hardware.touchscreen",
    "android.hardware.touchscreen.multitouch",
    "android.hardware.faketouch",
    "android.hardware.screen.landscape",
    "android.hardware.screen.portrait",
    "android.hardware.audio.output",
    "android.hardware.wifi",
    "android.hardware.ethernet",
    "android.hardware.location",
    "android.hardware.location.network",
    "android.hardware.ram.normal",
    "android.software.app_widgets",
    "android.software.webview",
];
/// Apps that change the phone around them, or need a part that is not there. Many list one of these besides what they are:
/// Element is a messenger that can also call, and KeePassDX brings a keyboard. So one that is anything else as well is shown.
const NOT_HERE: [&str; 29] = [
    "Accessibility",
    "App Manager",
    "App Store & Updater",
    "Battery",
    "Camera",
    "Clipboard",
    "Contact",
    "DNS & Hosts",
    "Digital Wellbeing",
    "Emergency Action",
    "Firewall",
    "Flashlight",
    "Icon Pack",
    "Keyboard & IME",
    "Launcher",
    "Location Tracker & Sharer",
    "Network Analyzer",
    "Notification",
    "OCR",
    "Phone & SMS",
    "Push",
    "Recorder",
    "Remote Controller",
    "Speech Recognizer",
    "Text to Speech",
    "Theming",
    "VPN & Proxy",
    "Volume",
    "Wallpaper",
];
/// These say nothing about what an app is for.
const VAGUE: [&str; 8] = ["Connectivity", "Development", "Graphics", "Internet", "Multimedia", "Security", "System", "Writing"];
const DANGEROUS: [&str; 2] = ["KnownVuln", "NSFW"];

type Local<T> = BTreeMap<String, T>;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Entry {
    timestamp: i64,
    index: Piece,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Piece {
    name: String,
    sha256: String,
    size: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Package {
    metadata: Meta,
    versions: BTreeMap<String, Version>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Meta {
    name: Local<String>,
    summary: Local<String>,
    description: Local<String>,
    author_name: String,
    license: String,
    categories: Vec<String>,
    icon: Local<Piece>,
    screenshots: Screens,
    web_site: String,
    source_code: String,
    issue_tracker: String,
    donate: Vec<String>,
    last_updated: i64,
    preferred_signer: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Screens {
    phone: Local<Vec<Piece>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Version {
    file: Piece,
    manifest: Manifest,
    release_channels: Vec<String>,
    anti_features: BTreeMap<String, IgnoredAny>,
    whats_new: Local<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Manifest {
    nativecode: Vec<String>,
    version_name: String,
    version_code: i64,
    uses_sdk: Sdk,
    signer: Signer,
    uses_permission: Vec<Named>,
    features: Vec<Named>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Sdk {
    min_sdk_version: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Signer {
    sha256: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Named {
    name: String,
}

// ------------------------------------------------------------------------------- texts

/// "sk_SK.UTF-8" is `sk-SK` here, and then any other `sk`.
pub fn languages(vars: &[Option<String>]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for l in vars.iter().flatten().flat_map(|v| v.split(':')) {
        let l = l.split(['.', '@']).next().unwrap_or_default().replace('_', "-");
        if !l.is_empty() && l != "C" && l != "POSIX" && !all.contains(&l) {
            all.push(l);
        }
    }
    all
}

pub fn my_languages() -> Vec<String> {
    let var = |n: &str| std::env::var(n).ok();
    languages(&[var("LANGUAGE"), var("LC_ALL").or_else(|| var("LC_MESSAGES")).or_else(|| var("LANG"))])
}

fn pick<'a, T>(all: &'a Local<T>, languages: &[String]) -> Option<&'a T> {
    let short = |l: &str| l.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    for l in languages {
        if let Some(t) = all.get(l) {
            return Some(t);
        }
        if let Some((_, t)) = all.iter().find(|(k, _)| short(k) == short(l)) {
            return Some(t);
        }
    }
    all.get("en-US").or_else(|| all.iter().find(|(k, _)| short(k) == "en").map(|(_, t)| t)).or_else(|| all.values().next())
}

/// Some texts are half HTML. Only the words are kept, and not without end.
fn plain(text: &str, most: usize) -> String {
    let mut out = String::with_capacity(text.len().min(most * 2));
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let is_tag = tail[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match tail.find('>') {
            Some(end) if is_tag => {
                let tag = tail[1..end].trim_end_matches('/').trim().to_lowercase();
                match tag.split(' ').next().unwrap_or_default() {
                    "br" | "/p" | "/li" | "/h1" | "/h2" | "/h3" => out.push('\n'),
                    "li" | "/ul" | "/ol" => {
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        if tag.starts_with("li") {
                            out.push_str("• ");
                        }
                    }
                    _ => {}
                }
                rest = &tail[end + 1..];
            }
            _ => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    for (code, sign) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&apos;", "'"), ("&nbsp;", " "), ("&amp;", "&")] {
        out = out.replace(code, sign);
    }
    let mut lines: Vec<&str> = Vec::new();
    for l in out.lines().map(str::trim_end) {
        if !(l.is_empty() && lines.last().is_none_or(|p| p.is_empty())) {
            lines.push(l);
        }
    }
    let text = lines.join("\n");
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_string();
    }
    let cut: String = text.chars().take(most).collect();
    let end = cut.rfind(['\n', ' ']).unwrap_or(cut.len());
    format!("{}…", cut[..end].trim_end())
}

fn one_line(text: &str, most: usize) -> String {
    plain(text, most).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn web(url: &str) -> String {
    if url.starts_with("https://") || url.starts_with("http://") { url.to_string() } else { String::new() }
}

/// A path below the source, and nothing that leads out of it
fn inside(path: &str) -> String {
    let ok = path.starts_with('/') && !path.contains("..") && !path.contains(['?', '#', '"', '\\', ' ']) && !path.chars().any(char::is_control);
    if ok { path.to_string() } else { String::new() }
}

// -------------------------------------------------------------------------------- apps

fn fits(v: &Version) -> bool {
    let m = &v.manifest;
    v.release_channels.is_empty()
        && (m.nativecode.is_empty() || m.nativecode.iter().any(|n| n == "arm64-v8a"))
        && m.uses_sdk.min_sdk_version <= NEWEST_SDK
        && m.features.iter().all(|f| !f.name.starts_with("android.") || THERE.contains(&f.name.as_str()))
        && !v.anti_features.keys().any(|a| DANGEROUS.contains(&a.as_str()))
        && v.file.name.ends_with(".apk")
        && !inside(&v.file.name).is_empty()
        && v.file.sha256.len() == 64
}

fn is_for_phones(categories: &[String]) -> bool {
    let phone = |c: &String| NOT_HERE.contains(&c.as_str());
    categories.iter().any(phone) && categories.iter().all(|c| phone(c) || VAGUE.contains(&c.as_str()))
}

fn app(package: &str, p: &Package, languages: &[String]) -> Option<App> {
    let m = &p.metadata;
    if !is_valid_android_package(package) || is_for_phones(&m.categories) {
        return None;
    }
    let theirs = |v: &Version| v.manifest.signer.sha256.contains(&m.preferred_signer);
    let v = p.versions.values().filter(|v| fits(v)).max_by_key(|&v| (v.manifest.version_code, theirs(v)))?;
    let wants = |names: &[&str]| v.manifest.uses_permission.iter().any(|w| w.name.strip_prefix("android.permission.").is_some_and(|w| names.contains(&w)));
    let text = |all: &Local<String>| pick(all, languages).cloned().unwrap_or_default();
    let name = one_line(&text(&m.name), 80);
    let site = [&m.web_site, &m.source_code].into_iter().map(|u| web(u)).find(|u| !u.is_empty()).unwrap_or_default();
    Some(App {
        package: package.to_string(),
        name: if name.is_empty() { package.to_string() } else { name },
        summary: one_line(&text(&m.summary), 200),
        about: plain(&text(&m.description), 3000),
        maker: one_line(&m.author_name, 80),
        license: m.license.clone(),
        kinds: m.categories.clone(),
        icon: pick(&m.icon, languages).map(|i| inside(&i.name)).unwrap_or_default(),
        pictures: pick(&m.screenshots.phone, languages).into_iter().flatten().map(|s| inside(&s.name)).filter(|s| !s.is_empty()).take(8).collect(),
        site,
        issues: web(&m.issue_tracker),
        donate: m.donate.first().map(|u| web(u)).unwrap_or_default(),
        updated: m.last_updated / 1000,
        version: one_line(&v.manifest.version_name, 40),
        code: v.manifest.version_code,
        news: plain(&text(&v.whats_new), 800),
        file: v.file.name.clone(),
        size: v.file.size,
        sha256: v.file.sha256.to_lowercase(),
        signed: v.manifest.signer.sha256.clone(),
        internet: wants(&["INTERNET"]),
        files: wants(&["READ_EXTERNAL_STORAGE", "WRITE_EXTERNAL_STORAGE", "MANAGE_EXTERNAL_STORAGE", "READ_MEDIA_IMAGES", "READ_MEDIA_VIDEO", "READ_MEDIA_AUDIO"]),
        warns: v.anti_features.keys().cloned().collect(),
    })
}

/// Goes through the big list one app after the other: all of it at once would need half a gigabyte.
struct Whole<'a>(&'a [String]);
struct Packages<'a>(&'a [String]);

impl<'de> Visitor<'de> for Whole<'_> {
    type Value = Vec<App>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("F-Droid's list")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Vec<App>, A::Error> {
        let mut apps = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            if key == "packages" {
                apps = map.next_value_seed(Packages(self.0))?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(apps)
    }
}

impl<'de> DeserializeSeed<'de> for Packages<'_> {
    type Value = Vec<App>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Vec<App>, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Packages<'_> {
    type Value = Vec<App>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the apps")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Vec<App>, A::Error> {
        let mut apps = Vec::new();
        while let Some((package, value)) = map.next_entry::<String, serde_json::Value>()? {
            // One odd entry must not cost all the others.
            if let Ok(p) = serde_json::from_value::<Package>(value) {
                apps.extend(app(&package, &p, self.0));
            }
        }
        Ok(apps)
    }
}

pub fn read_index(from: impl Read, languages: &[String]) -> Result<Vec<App>, String> {
    let mut d = serde_json::Deserializer::from_reader(from);
    d.deserialize_map(Whole(languages)).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------- the signature

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The value of `key` in the part of a manifest that begins with `Name: <name>`, or in its head.
fn listed<'a>(manifest: &'a str, name: Option<&str>, key: &str) -> Option<&'a str> {
    let mut part = None;
    for line in manifest.lines() {
        match line.split_once(": ") {
            Some(("Name", n)) => part = Some(n),
            Some((k, v)) if k == key && part == name => return Some(v),
            _ => {}
        }
    }
    None
}

/// Does the signed part vouch for the manifest, and that one for the entry?
fn vouches(signed: &str, manifest: &[u8], entry: &[u8]) -> bool {
    let sum = |b: &[u8]| base64(&Sha256::digest(b));
    listed(signed, None, "SHA-256-Digest-Manifest") == Some(sum(manifest).as_str())
        && std::str::from_utf8(manifest).is_ok_and(|m| listed(m, Some("entry.json"), "SHA-256-Digest") == Some(sum(entry).as_str()))
}

fn checked_entry(jar: &Path, dir: &Path) -> Result<Entry, String> {
    let part = |name: &str| -> Result<Vec<u8>, String> {
        let out = Command::new("unzip").arg("-p").arg(jar).arg(name).output().map_err(|e| format!("unzip: {e}"))?;
        if out.status.success() && !out.stdout.is_empty() { Ok(out.stdout) } else { Err("F-Droid's list has another form than expected.".into()) }
    };
    let (entry, manifest, signed) = (part("entry.json")?, part("META-INF/MANIFEST.MF")?, part("META-INF/CIARANG.SF")?);
    let signature = part("META-INF/CIARANG.RSA")?;
    let (cert, sf, rsa) = (dir.join("cert.pem"), dir.join("signed"), dir.join("signature"));
    for (file, content) in [(&cert, CERTIFICATE.as_bytes()), (&sf, signed.as_slice()), (&rsa, signature.as_slice())] {
        fs::write(file, content).map_err(|e| e.to_string())?;
    }
    // Only our own copy of the certificate counts, not the one that comes with the file.
    let ok = Command::new("openssl")
        .args(["cms", "-verify", "-binary", "-inform", "DER", "-noverify", "-nointern", "-certfile"])
        .arg(&cert)
        .arg("-in")
        .arg(&rsa)
        .arg("-content")
        .arg(&sf)
        .args(["-out", "/dev/null"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("openssl: {e}"))?
        .success();
    if !ok || !std::str::from_utf8(&signed).is_ok_and(|s| vouches(s, &manifest, &entry)) {
        return Err("The list is not signed by F-Droid. It was not used.".into());
    }
    serde_json::from_slice(&entry).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------- fetching

fn why(code: Option<i32>) -> String {
    match code {
        Some(5..=7 | 28 | 35 | 52 | 56) => "F-Droid cannot be reached. Is the PC online?",
        Some(23) => "There is not enough room on this PC.",
        Some(22) => "F-Droid does not have this file any more. Check for updates and try again.",
        _ => "It could not be downloaded.",
    }
    .into()
}

/// Downloads `path` from the source, and says now and then how many bytes there are.
fn fetch(path: &str, to: &Path, most: u64, mut so_far: impl FnMut(u64)) -> Result<(), String> {
    let mut child = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--compressed", "--connect-timeout", "15", "--speed-limit", "200", "--speed-time", "40", "--retry", "3", "--max-filesize", &most.to_string(), "-o"])
        .arg(to)
        .arg(format!("{SOURCE}{path}"))
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        std::thread::sleep(Duration::from_millis(250));
        so_far(fs::metadata(to).map_or(0, |m| m.len()));
    };
    if status.success() { Ok(()) } else { Err(why(status.code())) }
}

fn sum_of(file: &Path) -> io::Result<String> {
    let mut sum = Sha256::new();
    io::copy(&mut File::open(file)?, &mut sum)?;
    Ok(format!("{:x}", sum.finalize()))
}

/// A folder for one download, gone afterwards.
pub struct Desk(pub PathBuf);

impl Desk {
    pub fn new(cache_home: &Path) -> Result<Self, String> {
        let all = cache_home.join("ultima/android");
        // What a power cut has left behind
        for old in fs::read_dir(&all).into_iter().flatten().flatten() {
            let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a > Duration::from_secs(86400)) {
                let _ = fs::remove_dir_all(old.path());
            }
        }
        let at = all.join(std::process::id().to_string());
        fs::create_dir_all(&at).map_err(|e| e.to_string())?;
        Ok(Self(at))
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Gets the list if there is a newer one. How many apps are in it now, and was it new?
pub fn refresh(data_home: &Path, cache_home: &Path) -> Result<(usize, bool), String> {
    let desk = Desk::new(cache_home)?;
    let jar = desk.0.join("entry.jar");
    fetch("/entry.jar", &jar, 1 << 20, |_| {})?;
    let entry = checked_entry(&jar, &desk.0)?;
    let languages = my_languages();
    let language = languages.join(" ");
    let to = catalog_file(data_home);
    if let Some(old) = Catalog::load(data_home) {
        // (never back to an older one, which could hold faults that are known by now)
        if entry.timestamp < old.made || entry.timestamp == old.made && language == old.language {
            // Its age says when somebody has looked last.
            let _ = File::options().append(true).open(&to).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            return Ok((old.apps.len(), false));
        }
    }
    let index = desk.0.join("index.json");
    let path = inside(&entry.index.name);
    if path.is_empty() {
        return Err("F-Droid's list has another form than expected.".into());
    }
    fetch(&path, &index, 400 << 20, |_| {})?;
    if sum_of(&index).map_err(|e| e.to_string())? != entry.index.sha256.to_lowercase() {
        return Err("The list arrived damaged. Please try again.".into());
    }
    let mut apps = read_index(BufReader::with_capacity(1 << 16, File::open(&index).map_err(|e| e.to_string())?), &languages)?;
    if apps.len() < 100 {
        return Err("F-Droid's list has another form than expected.".into());
    }
    apps.sort_by_key(|a| std::cmp::Reverse(a.updated));
    let count = apps.len();
    let new = to.with_extension("new");
    let write = || -> io::Result<()> {
        fs::create_dir_all(to.parent().unwrap_or(Path::new("/")))?;
        let mut f = io::BufWriter::new(File::create(&new)?);
        serde_json::to_writer(&mut f, &Catalog { made: entry.timestamp, language, apps })?;
        f.flush()?;
        f.get_ref().sync_all()?;
        fs::rename(&new, &to)
    };
    write().map_err(|e| format!("The list could not be saved: {e}"))?;
    Ok((count, true))
}

/// Downloads the file of an app and makes sure that it is the one in the list.
pub fn download(app: &App, desk: &Desk, mut progress: impl FnMut(f64)) -> Result<PathBuf, String> {
    let path = inside(&app.file);
    if path.is_empty() {
        return Err("This app is not in the list any more.".into());
    }
    let to = desk.0.join("app.apk");
    fetch(&path, &to, app.size.max(1), |bytes| progress(bytes as f64 / app.size.max(1) as f64))?;
    if sum_of(&to).map_err(|e| e.to_string())? != app.sha256 {
        return Err("The app arrived damaged. It was not installed.".into());
    }
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"{"repo":{"name":{"en-US":"F-Droid"}},"packages":{
      "org.a.good":{"metadata":{"name":{"en-US":"Good","sk":"Dobrá"},"summary":{"en-US":"Does\ngood"},"description":{"en-US":"<p>One &amp; two</p><ul><li>a</li></ul> 1 < 2"},"license":"MIT","categories":["Note"],"lastUpdated":1700000000000,"icon":{"en-US":{"name":"/org.a.good/en-US/icon.png"}},"screenshots":{"phone":{"en-US":[{"name":"/a.png"},{"name":"/../b.png"}]}},"webSite":"javascript:x","sourceCode":"https://x.org","preferredSigner":"bb"},
        "versions":{
          "1":{"file":{"name":"/good_1.apk","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":5},"manifest":{"versionName":"1","versionCode":1,"signer":{"sha256":["bb"]}}},
          "2":{"file":{"name":"/good_2.apk","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":5},"manifest":{"versionName":"2","versionCode":2,"nativecode":["armeabi-v7a","arm64-v8a"],"usesSdk":{"minSdkVersion":21},"signer":{"sha256":["bb"]},"usesPermission":[{"name":"android.permission.INTERNET"}]},"antiFeatures":{"Ads":{}},"whatsNew":{"en-US":"More"}},
          "3":{"file":{"name":"/good_3.apk","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":5},"manifest":{"versionName":"3","versionCode":3,"usesSdk":{"minSdkVersion":33}}},
          "4":{"file":{"name":"/good_4.apk","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":5},"manifest":{"versionName":"4","versionCode":4},"releaseChannels":["Beta"]}}},
      "org.a.keys":{"metadata":{"categories":["Keyboard & IME"]},"versions":{"1":{"file":{"name":"/k.apk","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"manifest":{"versionCode":1}}}},
      "org.a.lens":{"metadata":{},"versions":{"1":{"file":{"name":"/k.apk","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"manifest":{"versionCode":1,"features":[{"name":"android.hardware.camera"}]}}}},
      "org.a.odd":{"metadata":{"name":7},"versions":[]}
    }}"#;

    #[test]
    fn only_what_can_work_is_taken_from_the_list() {
        let apps = read_index(INDEX.as_bytes(), &["sk-SK".into()]).unwrap();
        assert_eq!(apps.len(), 1, "{apps:?}");
        let a = &apps[0];
        assert_eq!((a.name.as_str(), a.summary.as_str(), a.version.as_str(), a.code), ("Dobrá", "Does good", "2", 2));
        assert_eq!(a.about, "One & two\n• a\n 1 < 2");
        assert_eq!((a.pictures.as_slice(), a.site.as_str(), a.updated), (&["/a.png".to_string()][..], "https://x.org", 1_700_000_000));
        assert!(a.internet && !a.files && a.warns == ["Ads"] && a.news == "More" && a.signed == ["bb"]);
        assert!(read_index("{\"packages\":".as_bytes(), &[]).is_err());
    }

    #[test]
    fn a_phone_thing_that_is_something_else_too_is_shown() {
        let phone = |c: &[&str]| is_for_phones(&c.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        assert!(phone(&["Keyboard & IME"]) && phone(&["Keyboard & IME", "System"]) && phone(&["VPN & Proxy", "Internet", "Security"]));
        assert!(!phone(&["Messaging", "Phone & SMS"]) && !phone(&["Password & 2FA", "Keyboard & IME"]) && !phone(&["Weather", "Wallpaper"]));
        assert!(!phone(&["System"]) && !phone(&[]));
    }

    #[test]
    fn texts_and_languages() {
        assert_eq!(languages(&[Some("sk:en_GB".into()), Some("sk_SK.UTF-8".into())]), ["sk", "en-GB", "sk-SK"]);
        assert!(languages(&[Some("C.UTF-8".into()), None]).is_empty());
        let all: Local<i32> = [("de-DE".to_string(), 1), ("en-GB".to_string(), 2), ("pt-BR".to_string(), 3)].into();
        assert_eq!((pick(&all, &["pt".into()]), pick(&all, &["fr".into()]), pick(&all, &["de".into()])), (Some(&3), Some(&2), Some(&1)));
        assert_eq!(plain("one two three", 9), "one two…");
        assert_eq!(plain("a<br/>\n\n\nb", 99), "a\n\nb");
        assert!(inside("/a/../b").is_empty() && inside("a").is_empty() && inside("/a b").is_empty() && !inside("/a_1.apk").is_empty());
    }

    #[test]
    fn the_signature_covers_the_entry() {
        assert_eq!((base64(b"a").as_str(), base64(b"ab").as_str(), base64(b"abc").as_str(), base64(b"").as_str()), ("YQ==", "YWI=", "YWJj", ""));
        let entry = b"{}";
        let manifest = format!("Manifest-Version: 1.0\r\n\r\nName: entry.json\r\nSHA-256-Digest: {}\r\n\r\n", base64(&Sha256::digest(entry)));
        let signed = format!("Signature-Version: 1.0\r\nSHA-256-Digest-Manifest: {}\r\n\r\n", base64(&Sha256::digest(manifest.as_bytes())));
        assert!(vouches(&signed, manifest.as_bytes(), entry));
        assert!(!vouches(&signed, manifest.as_bytes(), b"{ }"));
        assert!(!vouches(&signed, manifest.replace("1.0", "1.1").as_bytes(), entry));
        assert!(!vouches("", b"", b""));
    }
}
