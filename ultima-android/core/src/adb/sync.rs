// Some texts follow Android (Apache-2.0), see NOTICE
//! `adb push`, `adb pull` and `adb ls`: files as pieces of at most 64 KiB, none of which waits here for the next one.
use super::cmds::{list, mkdirs, stat};
use super::*;
use crate::vfs::Stat;

fn old(s: &Stat) -> [u32; 3] { [s.mode, s.size.min(u32::MAX as u64) as u32, (s.mtime / 1000) as u32] }
/// The body of stat_v2: error, device, inode, mode, links, user, group, size, three times
fn full(r: &Result<Stat, i32>) -> Vec<u8> {
    let (e, s) = match r { Ok(s) => (0u32, *s), Err(e) => (*e as u32, Stat::default()) };
    let mut v = e.to_le_bytes().to_vec();
    v.extend((if e == 0 { 0xfe01u64 } else { 0 }).to_le_bytes());
    v.extend(s.ino.to_le_bytes());
    for x in [s.mode, s.nlink, 0, 0] { v.extend(x.to_le_bytes()); }
    v.extend(s.size.to_le_bytes());
    for _ in 0..3 { v.extend((s.mtime / 1000).to_le_bytes()); }
    v
}
fn msg(id: &[u8; 4], v: &[u32]) -> Vec<u8> { let mut o = id.to_vec(); for x in v { o.extend(x.to_le_bytes()); } o }
fn fail(m: &str) -> Vec<u8> { let mut o = msg(b"FAIL", &[m.len() as u32]); o.extend(m.bytes()); o }

pub async fn serve(cx: Cx, rx: Rc<Pipe>, tx: Rc<Pipe>) {
    loop {
        let h = match rx.exact(&cx, 8).await { Some(h) => h, None => return };
        let n = word(&h[4..]) as usize;
        if &h[..4] == b"QUIT" { return; }
        if n > 4096 { tx.write(&cx, &fail("path too long")).await; return; }
        let p = match rx.exact(&cx, n).await { Some(p) => String::from_utf8_lossy(&p).trim_end_matches('\0').to_string(), None => return };
        let p = if p.starts_with('/') { p } else { format!("/{p}") };
        let ok = match &h[..4] {
            b"STAT" => { let s = stat(&cx, &p, false).unwrap_or_default(); tx.write(&cx, &msg(b"STAT", &old(&s))).await }
            k @ (b"STA2" | b"LST2") => { let mut o = k.to_vec(); o.extend(full(&stat(&cx, &p, k == b"STA2"))); tx.write(&cx, &o).await }
            k @ (b"LIST" | b"LIS2") => {
                let two = k == b"LIS2";
                let mut l = list(&cx, &p).unwrap_or_default();
                if !l.is_empty() || stat(&cx, &p, true).is_ok() { l.splice(0..0, [".".to_string(), "..".into()]); }
                for n in l {
                    let s = stat(&cx, &format!("{p}/{n}"), false);
                    let mut o = if two { let mut o = b"DNT2".to_vec(); o.extend(full(&s)); o.extend((n.len() as u32).to_le_bytes()); o } else { let s = s.unwrap_or_default(); let mut v = old(&s).to_vec(); v.push(n.len() as u32); msg(b"DENT", &v) };
                    o.extend(n.bytes());
                    if !tx.write(&cx, &o).await { return; }
                }
                let mut o = b"DONE".to_vec();
                o.resize(if two { 76 } else { 20 }, 0);
                tx.write(&cx, &o).await
            }
            b"RECV" => recv(&cx, &p, &tx).await,
            b"SEND" => match send(&cx, &p, &rx).await { Some(o) => tx.write(&cx, &o).await, None => return },
            k => { let m = format!("unknown request {}", String::from_utf8_lossy(k)); tx.write(&cx, &fail(&m)).await; return; }
        };
        if !ok { return; }
    }
}
async fn recv(cx: &Cx, p: &str, tx: &Pipe) -> bool {
    let f = match File::open(cx, p, 0, 0) { Ok(f) if stat(cx, p, true).map_or(true, |s| s.mode & 0o170000 != 0o040000) => f, Ok(_) => return tx.write(cx, &fail("read failed: Is a directory")).await, Err(e) => return tx.write(cx, &fail(&format!("open failed: {}", strerror(e)))).await };
    let mut at = 0;
    let mut b = vec![0u8; 8 + ROOM];
    loop {
        let n = match f.read(at, &mut b[8..]) { Ok(n) => n, Err(e) => return tx.write(cx, &fail(&format!("read failed: {}", strerror(e)))).await };
        if n == 0 { break; }
        b[..4].copy_from_slice(b"DATA");
        b[4..8].copy_from_slice(&(n as u32).to_le_bytes());
        if !tx.write(cx, &b[..8 + n]).await { return false; }
        at += n as u64;
    }
    tx.write(cx, &msg(b"DONE", &[0])).await
}
/// Returns the answer; None if the connection ended.
async fn send(cx: &Cx, spec: &str, rx: &Pipe) -> Option<Vec<u8>> {
    let (p, mode) = spec.rsplit_once(',').map_or((spec, 0o644), |(p, m)| (p, m.parse::<u32>().unwrap_or(0o644)));
    let mut err = None;
    let link = mode & 0o170000 == 0o120000;
    if let Some((d, _)) = p.rsplit_once('/') { if let Err(e) = mkdirs(cx, d) { err = Some(format!("secure_mkdirs() failed: {}", strerror(e))); } }
    let mut f = None;
    if err.is_none() && !link { match File::open(cx, p, 0o1102, mode & 0o777) { Ok(x) => f = Some(x), Err(e) => err = Some(format!("couldn't create file: {}", strerror(e))) } }
    if link { err = Some("Tinydroid's storage has no links".into()); }
    let mut at = 0u64;
    loop {
        let h = rx.exact(cx, 8).await?;
        let mut n = word(&h[4..]) as usize;
        if &h[..4] == b"DONE" {
            if let Some(e) = err { return Some(fail(&e)); }
            drop(f);
            let _ = cx.vm().ext.files.fs.set_mtime(p, n as i64 * 1000);
            return Some(msg(b"OKAY", &[0]));
        }
        if &h[..4] != b"DATA" || n > 64 << 10 { return Some(fail("invalid data message")); }
        while n > 0 {
            cx.until(|| if rx.shut.get() || !rx.q.borrow().is_empty() { Some(()) } else { None }).await;
            let mut q = rx.q.borrow_mut();
            if q.is_empty() { return None; }
            // straight from the queue to the file
            let k = n.min(q.as_slices().0.len());
            if let (Some(x), None) = (&f, &err) {
                let mut b = &q.as_slices().0[..k];
                while !b.is_empty() { match x.write(at, b) { Ok(w) if w > 0 => { at += w as u64; b = &b[w..]; } Ok(_) => { err = Some("write failed: No space left on device".into()); break; } Err(e) => { err = Some(format!("write failed: {}", strerror(e))); break; } } }
            }
            q.drain(..k);
            n -= k;
        }
    }
}
