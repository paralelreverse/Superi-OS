//! What no app may see, although it lies in the folder that is their whole world: the accounts that apps keep (`app-accounts`), and which addresses of the
//! computer's browser come back to an app (`schemes`, link.rs), and which Java methods are worth translating and which classes belong together (`warm`, dj/warm.rs in the core, `places`, near.rs; no secret, so they are not sealed). On Windows the first one is sealed for this user, elsewhere only he can read it.
/// Is this path of the guest one of ours? Windows does not care about big and small letters. (`akun`: accounts that an older version has left.)
pub fn ours(p: &str) -> bool { p.len() > 13 && p.as_bytes()[1] | 32 == b'd' && { let p = p.to_lowercase(); p.starts_with("/data/system/app-accounts") || p.starts_with("/data/system/warm") || p.starts_with("/data/system/places") || p.starts_with("/data/system/code-") || p.starts_with("/data/system/schemes") || p.starts_with("/data/system/akun") } }
/// A folder above them stays where it is, or somebody would find them somewhere else.
pub fn above(p: &str) -> bool { matches!(tinydroid_core::vfs::norm(p).to_lowercase().as_str(), "/" | "/data" | "/data/system") }
/// Without `put` what is there; with it that is kept, and nothing at all means that the file goes.
pub fn keep(data: &str, name: &str, put: Option<&[u8]>) -> Option<Vec<u8>> {
    let p = format!("{data}/data/system/{name}");
    // what was learned about methods and classes, for the platform and for each app
    let of = ["warm", "places"].into_iter().find(|n| name.starts_with(n));
    let open = of.is_some();
    let Some(b) = put else {
        let b = crate::disk::read(&p).ok()?;
        // (its time says when the app was open last: what has nothing new to say is not written again)
        if open { let _ = std::fs::OpenOptions::new().append(true).open(&p).and_then(|f| f.set_modified(std::time::SystemTime::now())); }
        return if open { Some(b) } else { crate::os::unseal(&b) };
    };
    if b.is_empty() { let _ = std::fs::remove_file(&p); return Some(vec![]); }
    let t = format!("{p}.new");
    let sealed;
    let b = if open { b } else { sealed = crate::os::seal(b)?; &sealed[..] };
    crate::os::private(&t, b).ok()?;
    crate::disk::wrote(&format!("/data/system/{name}"), b.len(), false);
    std::fs::rename(&t, &p).ok()?;
    // of apps that were not open for long, or are not there any more, nothing has to stay
    if let Some(of) = of {
        let mut l: Vec<_> = std::fs::read_dir(format!("{data}/data/system")).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().strip_prefix(of).map_or(false, |n| n.starts_with('-'))).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        if l.len() > 40 { l.sort(); for (_, p) in &l[..l.len() - 40] { let _ = std::fs::remove_file(p); } }
    }
    Some(vec![])
}

/// Files with code made from Java (dj/kept.rs in the core): `code-<app>.<n>`. One is written under another name until all of it is there, and never again. Those of
/// the apps that were open last stay; what is mapped does not go on Windows, and what an app had before its update goes when it is opened.
#[cfg(target_arch = "x86_64")]
pub fn shelf(data: &str, new: &mut Option<std::fs::File>, name: &str, what: tinydroid_core::dj::kept::Shelf) -> Option<usize> {
    use tinydroid_core::dj::kept::{Shelf::*, ANEW};
    use std::io::Write;
    let p = format!("{data}/data/system/{name}");
    let t = format!("{p}.new");
    match what {
        Is => {
            // an app is opened: nobody goes on with what it did not finish the last time
            let of = std::path::Path::new(&p);
            for k in 0..8 { let _ = std::fs::remove_file(of.with_extension(format!("{k}.new"))); }
            // all of it was made once more: that comes in the place of the others, before anybody has them. Those behind the first one go first: they do not fit to it
            let anew = of.with_extension(ANEW.to_string());
            if name.ends_with(".0") && anew.exists() && (1..ANEW).all(|k| { let p = of.with_extension(k.to_string()); !p.exists() || std::fs::remove_file(p).is_ok() }) { let _ = std::fs::rename(&anew, of); }
            let n = std::fs::metadata(&p).ok()?.len() as usize;
            // (its time says when the app was open last: see Begin)
            let _ = std::fs::OpenOptions::new().append(true).open(&p).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            Some(n)
        }
        Map(at, room) => crate::os::code::shelf(&p, at, room),
        Unmap(at, len) => { crate::os::code::unshelf(at, len); Some(0) }
        Rest(at, len) => { crate::os::code::rest(at, len); Some(0) }
        Begin => {
            // so many apps have files, and their first one says when they were open last. This one is among them
            let own = std::path::Path::new(&p).with_extension("0");
            let mut l: Vec<_> = std::fs::read_dir(format!("{data}/data/system")).ok()?.flatten().filter(|e| { let n = e.file_name(); let n = n.to_string_lossy(); n.starts_with("code-") && n.ends_with(".0") && e.path() != own }).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
            l.sort();
            for (_, p) in l.iter().take(l.len().saturating_sub(MOST - 1)) { for k in 0..8 { let _ = std::fs::remove_file(p.with_extension(k.to_string())); } }
            let _ = std::fs::remove_file(&t);
            crate::os::private(&t, b"").ok()?;
            *new = Some(std::fs::OpenOptions::new().append(true).open(&t).ok()?);
            Some(0)
        }
        // Windows does not write what lies in pages that the packer has locked (disk.rs), and it had the time for that since the last piece: by way of the stack
        Add(b) => { let f = new.as_mut()?; let mut s = [0u8; 8192]; for c in b.chunks(s.len()) { s[..c.len()].copy_from_slice(c); f.write_all(&s[..c.len()]).ok()?; } crate::disk::wrote(&format!("/data/system/{name}"), b.len(), false); Some(b.len()) }
        End => { let f = new.take()?; if f.sync_data().is_err() { drop(f); let _ = std::fs::remove_file(&t); return None; } drop(f); std::fs::rename(&t, &p).ok()?; Some(0) }
        Remove => { *new = None; let _ = (std::fs::remove_file(&t), std::fs::remove_file(&p)); Some(0) }
    }
}
/// So many apps have code of theirs kept, and one more is that of the platform (`code-android.0`), which each app asks for when it is opened
#[cfg(target_arch = "x86_64")]
const MOST: usize = 13;
/// This program, and when it was made
pub fn program() -> Option<u64> {
    let m = std::env::current_exe().ok()?.metadata().ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in env!("CARGO_PKG_VERSION").bytes().chain(m.len().to_le_bytes()).chain(t.as_nanos().to_le_bytes()) { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); }
    Some(h)
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use tinydroid_core::dj::kept::Shelf;
    /// The app that has its code for the longest time is used every day. Then it stays when others come, and so does what it has itself when it writes more
    #[test]
    fn code_of_the_app_that_was_open_last_stays() {
        let d = std::env::temp_dir().join(format!("tinydroid-vault-{}", std::process::id()));
        let dir = d.join("data/system");
        std::fs::create_dir_all(&dir).unwrap();
        let data = d.to_str().unwrap().to_string();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(1_000_000);
        // the first one is the oldest
        for k in 0..MOST as u64 { let p = dir.join(format!("code-{k:08x}.0")); std::fs::write(&p, b"code").unwrap(); std::fs::File::options().append(true).open(&p).unwrap().set_modified(old + std::time::Duration::from_secs(k)).unwrap(); }
        let there = |n: &str| dir.join(n).exists();
        let mut f = None;
        let mut write = |n: &str| { assert!(shelf(&data, &mut f, n, Shelf::Begin).is_some() && shelf(&data, &mut f, n, Shelf::Add(b"more")).is_some() && shelf(&data, &mut f, n, Shelf::End).is_some()); };
        assert!(shelf(&data, &mut None, "code-00000000.0", Shelf::Is) == Some(4));
        write("code-00000000.1");
        let (first, second) = (there("code-00000000.0"), there("code-00000000.1"));
        write("code-000000ff.0");
        // the first app makes all of its code once more: until it is opened again nothing changes
        std::fs::write(dir.join("code-000000ff.1"), b"code").unwrap();
        write("code-000000ff.7");
        let len = |n: &str| std::fs::metadata(dir.join(n)).map_or(0, |m| m.len());
        assert_eq!((len("code-000000ff.0"), len("code-000000ff.1"), len("code-000000ff.7")), (4, 4, 4));
        std::fs::write(dir.join("code-000000ff.7"), b"another").unwrap();
        assert_eq!(shelf(&data, &mut None, "code-000000ff.0", Shelf::Is), Some(7));
        assert_eq!((len("code-000000ff.0"), len("code-000000ff.1"), len("code-000000ff.7")), (7, 0, 0));
        let after = (there("code-00000000.0"), there("code-00000001.0"), there("code-000000ff.0"));
        std::fs::remove_dir_all(&d).unwrap();
        assert!(first && second, "an app that writes its second file loses its first one");
        assert_eq!(after, (true, false, true), "the app that was open last loses its code, not the one that nobody opened");
    }
    /// The same for what was learned about an app: it is written when there is something new, and that is not each time that the app is open.
    #[test]
    fn lists_of_the_app_that_was_open_last_stay() {
        let d = std::env::temp_dir().join(format!("tinydroid-lists-{}", std::process::id()));
        let dir = d.join("data/system");
        std::fs::create_dir_all(&dir).unwrap();
        let data = d.to_str().unwrap().to_string();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(1_000_000);
        for k in 0..40u64 { let p = dir.join(format!("warm-{k:02}")); std::fs::write(&p, b"list").unwrap(); std::fs::File::options().append(true).open(&p).unwrap().set_modified(old + std::time::Duration::from_secs(k)).unwrap(); }
        assert_eq!(keep(&data, "warm-00", None).as_deref(), Some(&b"list"[..]));
        assert!(keep(&data, "warm-new", Some(b"list")).is_some());
        let left = ["warm-00", "warm-01", "warm-02", "warm-new"].map(|n| dir.join(n).exists());
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(left, [true, false, true, true]);
    }
}
