//! Moves everything over: copy, compare every byte, and only then use the copy. Windows is only read.
//! It may be stopped at any time, also by a power cut, and goes on where it was.

use crate::files::{is_clutter, Kind, Place};
use crate::link::Link;
use crate::windows::{special, Special};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use ultima_winbox::programs::{from_windows, FROM_WINDOWS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    OnlyOnline,
    Encrypted,
    Unreadable,
    /// A link to another place. What it leads to is moved on its own, if it is anybody's.
    IsALink,
    TooDeep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub path: PathBuf,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Waiting,
    /// In its place and the same as in Windows, byte for byte.
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub name: String,
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
    /// The folder of the box, if it is a program.
    #[serde(default)]
    pub box_root: Option<PathBuf>,
    #[serde(default)]
    pub state: State,
    #[serde(default)]
    pub files: u64,
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
    /// What was in Windows when it was moved. Something may be added there later.
    #[serde(default)]
    pub seen: Seen,
}

impl Order {
    /// Files that will be gone with Windows. Links lead to something that is moved on its own, and what is
    /// only online stays online.
    pub fn lost(&self) -> usize {
        self.left_out.iter().filter(|l| !matches!(l.why, Why::IsALink | Why::OnlyOnline)).count()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub files: u64,
    pub bytes: u64,
    /// Seconds since 1970.
    pub newest: u64,
}

pub fn seen(from: &Path) -> Seen {
    let mut all = Seen::default();
    let mut work = Work { done: 0, tell: &mut |_, _| true, files: 0, left_out: Vec::new() };
    let _ = each_file(from, Path::new(""), 0, &mut work, &mut |_, meta, _, _| {
        if meta.is_file() {
            let when = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            all = Seen { files: all.files + 1, bytes: all.bytes + meta.len(), newest: all.newest.max(when.map_or(0, |w| w.as_secs())) };
        }
        Ok(())
    });
    all
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Copy,
    Compare,
}

/// Told several times a second. The answer `false` stops it.
pub type Tell<'a> = &'a mut dyn FnMut(Step, u64) -> bool;

#[derive(Debug)]
pub enum Problem {
    /// The person has stopped it.
    Stopped,
    /// Something is where the copy belongs.
    InTheWay(PathBuf),
    /// Windows was started in between, or a disk is failing.
    Different(PathBuf),
    Disk(PathBuf, io::Error),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped => write!(f, "Stopped. It goes on from here the next time."),
            Self::InTheWay(p) => write!(f, "There is already something else at {}.", p.display()),
            Self::Different(p) => write!(f, "The copy of {} is not the same as the file in Windows. Nothing was lost: Windows still has it.", p.display()),
            Self::Disk(p, e) if e.raw_os_error() == Some(28) => write!(f, "This PC has no room left ({}).", p.display()),
            Self::Disk(p, e) => write!(f, "{} could not be written: {e}", p.display()),
        }
    }
}

const DEEPEST: usize = 200;
const PIECE: usize = 1 << 20;
/// Names in Windows may be longer than Linux allows, if the letters are not English.
const LONGEST_NAME: usize = 255;

fn at(path: &Path) -> impl Fn(io::Error) -> Problem + '_ {
    move |e| Problem::Disk(path.into(), e)
}

/// The name it gets here. Almost always the same.
fn name_here(name: &str) -> String {
    if name.len() <= LONGEST_NAME {
        return name.into();
    }
    let ending = name.rsplit_once('.').map(|(_, e)| format!(".{e}")).filter(|e| e.len() < 20).unwrap_or_default();
    // Two long names may begin alike.
    let sum = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let ending = format!("~{:08x}{ending}", sum as u32);
    let mut end = LONGEST_NAME - ending.len();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ending}", &name[..end])
}

struct Work<'a> {
    done: u64,
    tell: Tell<'a>,
    files: u64,
    left_out: Vec<LeftOut>,
}

impl Work<'_> {
    fn more(&mut self, step: Step, bytes: u64) -> Result<(), Problem> {
        self.done += bytes;
        if (self.tell)(step, self.done) { Ok(()) } else { Err(Problem::Stopped) }
    }
}

/// Every file below `from` with its place below `to`. What cannot be moved is noted, never passed over in silence.
fn each_file(from: &Path, to: &Path, deep: usize, work: &mut Work<'_>, act: &mut dyn FnMut(&Path, &fs::Metadata, &Path, &mut Work<'_>) -> Result<(), Problem>) -> Result<(), Problem> {
    let Ok(meta) = from.symlink_metadata() else {
        work.left_out.push(LeftOut { path: from.into(), why: Why::Unreadable });
        return Ok(());
    };
    let why = match special(from, &meta) {
        Some(Special::OnlyOnline) if !meta.is_dir() => Some(Why::OnlyOnline),
        Some(Special::Encrypted) if !meta.is_dir() => Some(Why::Encrypted),
        _ if meta.is_symlink() => Some(Why::IsALink),
        _ if meta.is_dir() && deep >= DEEPEST => Some(Why::TooDeep),
        _ => None,
    };
    if let Some(why) = why {
        work.left_out.push(LeftOut { path: from.into(), why });
        return Ok(());
    }
    if !meta.is_dir() {
        return act(from, &meta, to, work);
    }
    let Ok(entries) = fs::read_dir(from) else {
        work.left_out.push(LeftOut { path: from.into(), why: Why::Unreadable });
        return Ok(());
    };
    act(from, &meta, to, work)?;
    let mut names = Vec::new();
    for entry in entries {
        match entry {
            Ok(e) => names.push(e.file_name()),
            Err(_) => work.left_out.push(LeftOut { path: from.into(), why: Why::Unreadable }),
        }
    }
    names.sort();
    for name in names {
        let text = name.to_string_lossy();
        if !is_clutter(&text) {
            each_file(&from.join(&name), &to.join(name_here(&text)), deep + 1, work, act)?;
        }
    }
    Ok(())
}

fn copy(from: &Path, meta: &fs::Metadata, to: &Path, work: &mut Work<'_>) -> Result<(), Problem> {
    if meta.is_dir() {
        return fs::create_dir_all(to).map_err(at(to));
    }
    let when = meta.modified().ok();
    // Copied before it was stopped. A file only gets its name and time when all of it is there.
    if to.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == meta.len() && m.modified().ok() == when) {
        return work.more(Step::Copy, meta.len());
    }
    let Ok(mut source) = fs::File::open(from) else {
        work.left_out.push(LeftOut { path: from.into(), why: Why::Unreadable });
        return Ok(());
    };
    let new = to.with_file_name(".protos-moving");
    let mut file = fs::File::create(&new).map_err(at(to))?;
    let mut piece = vec![0u8; PIECE];
    loop {
        let n = match source.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                // A bad place on the old disk: the rest of the files must still come over.
                let _ = fs::remove_file(&new);
                work.left_out.push(LeftOut { path: from.into(), why: Why::Unreadable });
                return Ok(());
            }
        };
        file.write_all(&piece[..n]).map_err(at(to))?;
        work.more(Step::Copy, n as u64)?;
    }
    if let Some(when) = when {
        file.set_modified(when).map_err(at(to))?;
    }
    file.sync_all().map_err(at(to))?;
    drop(file);
    fs::rename(&new, to).map_err(at(to))
}

/// Forgets what the memory holds of the file, so that the comparison reads what is really on the disk.
fn from_the_disk(_file: &fs::File) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: only a hint about an open file.
        unsafe { libc::posix_fadvise(_file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
}

fn read_full(file: &mut fs::File, piece: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < piece.len() {
        match file.read(&mut piece[n..]) {
            Ok(0) => break,
            Ok(m) => n += m,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn compare(from: &Path, meta: &fs::Metadata, to: &Path, work: &mut Work<'_>) -> Result<(), Problem> {
    let different = || Problem::Different(from.into());
    if meta.is_dir() {
        return if to.is_dir() { Ok(()) } else { Err(different()) };
    }
    let Ok(mut copy) = fs::File::open(to) else { return Err(different()) };
    let Ok(mut source) = fs::File::open(from) else { return Err(different()) };
    from_the_disk(&copy);
    let (mut a, mut b) = (vec![0u8; PIECE], vec![0u8; PIECE]);
    loop {
        let n = read_full(&mut source, &mut a).map_err(|_| different())?;
        let m = read_full(&mut copy, &mut b).map_err(|_| different())?;
        if a[..n] != b[..m] {
            // The next try copies this one again.
            let _ = fs::remove_file(to);
            return Err(different());
        }
        if n == 0 {
            break;
        }
        work.more(Step::Compare, n as u64)?;
    }
    work.files += 1;
    Ok(())
}

/// The place where the copy grows. Next to its later place, so that the last step is only a new name.
fn growing(to: &Path) -> PathBuf {
    let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    to.with_file_name(name_here(&format!(".{name}.protos-moving")))
}

/// Moves one of them. `order` is moved or waiting afterwards, nothing in between.
pub fn run(order: &mut Order, tell: Tell<'_>) -> Result<(), Problem> {
    if order.state == State::Moved {
        return Ok(());
    }
    let to = order.to.clone();
    let is_our_link = || fs::read_link(&to).is_ok_and(|l| l == order.from);
    let is_empty = || fs::read_dir(&to).is_ok_and(|mut d| d.next().is_none());
    if to.symlink_metadata().is_ok() && !is_our_link() && !is_empty() {
        return Err(Problem::InTheWay(to));
    }
    let new = growing(&to);
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(at(folder))?;
    }
    let before = seen(&order.from);
    let mut work = Work { done: 0, tell, files: 0, left_out: Vec::new() };
    each_file(&order.from, &new, 0, &mut work, &mut copy)?;
    let left_out = std::mem::take(&mut work.left_out);
    work.done = 0;
    let skipped: Vec<PathBuf> = left_out.iter().filter(|l| l.why == Why::Unreadable).map(|l| l.path.clone()).collect();
    each_file(&order.from, &new, 0, &mut work, &mut |from, meta, to, work| {
        if skipped.iter().any(|s| s == from) { Ok(()) } else { compare(from, meta, to, work) }
    })?;
    if new.symlink_metadata().is_err() {
        // Nothing in it could be read at all. The shortcut stays.
        order.left_out = left_out;
        return Err(Problem::Different(order.from.clone()));
    }
    if is_our_link() {
        fs::remove_file(&to).map_err(at(&to))?;
    } else if to.is_dir() {
        fs::remove_dir(&to).map_err(at(&to))?;
    }
    fs::rename(&new, &to).map_err(at(&to))?;
    if let Some(root) = &order.box_root {
        let rest: Vec<_> = from_windows(root).into_iter().filter(|f| f.to != to).collect();
        let text = serde_json::to_string_pretty(&rest).unwrap_or_else(|_| "[]".into());
        fs::write(root.join(FROM_WINDOWS), text).map_err(at(root))?;
    }
    order.files = work.files;
    order.left_out = left_out;
    order.seen = before;
    order.state = State::Moved;
    Ok(())
}

/// What there is to move: the shortcuts become real folders, the programs get their folders into their boxes.
pub fn plan(c: &Path, links: &[Link], hidden: &[&Place], boxes: &[PathBuf], home: &Path) -> Vec<Order> {
    let order = |name: String, from: &Path, to: &Path, box_root: Option<PathBuf>| Order {
        name,
        from: from.into(),
        to: to.into(),
        bytes: crate::files::amount(from).bytes,
        box_root,
        state: State::Waiting,
        files: 0,
        left_out: Vec::new(),
        seen: Seen::default(),
    };
    let last = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // Other partitions stay when Windows goes. What is on them can stay there too.
    let mut all: Vec<Order> = links.iter().filter(|l| l.to.starts_with(c)).map(|l| order(last(&l.to), &l.to, &l.at, None)).collect();
    for p in hidden.iter().filter(|p| p.kind == Kind::Hidden) {
        let to = home.join("From Windows/Kept from programs").join(p.name.replace('/', "-"));
        let taken = all.iter().filter(|o| o.to == to).count();
        let to = if taken > 0 { to.with_file_name(format!("{} {}", last(&to), taken + 1)) } else { to };
        all.push(order(p.name.clone(), &p.path, &to, None));
    }
    for root in boxes {
        all.extend(from_windows(root).iter().map(|f| order(last(&f.from), &f.from, &f.to, Some(root.clone()))));
    }
    all
}

/// The boxes in this folder whose program is still on the Windows partition.
pub fn boxes(all: &Path) -> Vec<PathBuf> {
    let folders = fs::read_dir(all).into_iter().flatten().flatten();
    let mut roots: Vec<_> = folders.map(|e| e.path()).filter(|r| !from_windows(r).is_empty()).collect();
    roots.sort();
    roots
}

/// Room this PC needs before it begins, with some to spare so that it does not fill up to the last byte.
pub fn room_needed(orders: &[Order]) -> u64 {
    const SPARE: u64 = 4_000_000_000;
    let waiting = orders.iter().filter(|o| o.state == State::Waiting);
    let there = |o: &Order| crate::files::amount(&growing(&o.to)).bytes;
    waiting.map(|o| (o.bytes + o.bytes / 50).saturating_sub(there(o))).sum::<u64>() + SPARE
}

#[cfg(unix)]
pub fn room(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `s` is filled whenever the answer is 0.
    let s = unsafe { (libc::statvfs(path.as_ptr(), s.as_mut_ptr()) == 0).then(|| s.assume_init())? };
    #[allow(clippy::unnecessary_cast)]
    Some(s.f_bavail as u64 * s.f_frsize as u64)
}

/// The list on the disk, so that the next start knows what is done.
pub fn load(list: &Path) -> Vec<Order> {
    fs::read_to_string(list).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(orders: &[Order], list: &Path) -> io::Result<()> {
    if let Some(folder) = list.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = list.with_extension("new");
    let mut file = fs::File::create(&new)?;
    file.write_all(serde_json::to_string_pretty(orders)?.as_bytes())?;
    file.sync_all()?;
    fs::rename(new, list)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Place2(PathBuf);
    impl Place2 {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ultima-port-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("windows/Letters/old")).unwrap();
            fs::create_dir_all(dir.join("home")).unwrap();
            fs::write(dir.join("windows/Letters/to Anna.txt"), "Dear Anna").unwrap();
            fs::write(dir.join("windows/Letters/old/big.bin"), vec![7u8; 3 * PIECE + 5]).unwrap();
            fs::write(dir.join("windows/desktop.ini"), "x").unwrap();
            symlink("/etc", dir.join("windows/My Music")).unwrap();
            symlink(dir.join("windows"), dir.join("home/From Windows")).unwrap();
            Self(dir)
        }
        fn order(&self) -> Order {
            plan(&self.0, &[Link { at: self.0.join("home/From Windows"), to: self.0.join("windows") }], &[], &[], &self.0).remove(0)
        }
    }
    impl Drop for Place2 {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_shortcut_becomes_the_folder() {
        let p = Place2::new("whole");
        let mut o = p.order();
        run(&mut o, &mut |_, _| true).unwrap();
        let to = p.0.join("home/From Windows");
        assert!(to.symlink_metadata().unwrap().is_dir());
        assert_eq!(fs::read_to_string(to.join("Letters/to Anna.txt")).unwrap(), "Dear Anna");
        assert_eq!((o.state, o.files), (State::Moved, 2));
        assert_eq!(o.left_out, [LeftOut { path: p.0.join("windows/My Music"), why: Why::IsALink }]);
        let time = |f: PathBuf| f.metadata().unwrap().modified().unwrap();
        assert_eq!(time(to.join("Letters/to Anna.txt")), time(p.0.join("windows/Letters/to Anna.txt")));
        assert!(p.0.join("windows/Letters/old/big.bin").exists());
        assert_eq!(fs::read_dir(p.0.join("home")).unwrap().count(), 1);
    }

    #[test]
    fn stopped_anywhere_it_goes_on() {
        let p = Place2::new("stopped");
        let mut o = p.order();
        let to = p.0.join("home/From Windows");
        for stop_after in 1..=9 {
            let mut n = 0;
            let r = run(&mut o, &mut |_, _| {
                n += 1;
                n < stop_after
            });
            if r.is_ok() {
                break;
            }
            // Until everything is there and compared, the person sees the files in Windows.
            assert!(fs::read_link(&to).is_ok() && to.join("Letters/to Anna.txt").exists());
        }
        run(&mut o, &mut |_, _| true).unwrap();
        assert_eq!(fs::read(to.join("Letters/old/big.bin")).unwrap(), vec![7u8; 3 * PIECE + 5]);
    }

    #[test]
    fn a_wrong_copy_is_noticed_and_made_again() {
        let p = Place2::new("wrong");
        let mut o = p.order();
        let source = p.0.join("windows/Letters/old/big.bin");
        let copy = growing(&o.to).join("Letters/old/big.bin");
        let r = run(&mut o, &mut |step, _| {
            // The disk writes something else than it was told. Same size, same time.
            if step == Step::Compare && copy.exists() {
                let when = source.metadata().unwrap().modified().unwrap();
                let mut bad = vec![7u8; 3 * PIECE + 5];
                bad[2 * PIECE] = 8;
                fs::write(&copy, bad).unwrap();
                fs::File::options().write(true).open(&copy).unwrap().set_modified(when).unwrap();
            }
            true
        });
        assert!(matches!(r, Err(Problem::Different(_))) && o.state == State::Waiting && fs::read_link(&o.to).is_ok());
        run(&mut o, &mut |_, _| true).unwrap();
        assert_eq!(fs::read(o.to.join("Letters/old/big.bin")).unwrap(), vec![7u8; 3 * PIECE + 5]);
    }

    #[test]
    fn nothing_of_the_person_is_overwritten() {
        let p = Place2::new("taken");
        let mut o = p.order();
        fs::remove_file(&o.to).unwrap();
        fs::create_dir(&o.to).unwrap();
        fs::write(o.to.join("mine.txt"), "mine").unwrap();
        assert!(matches!(run(&mut o, &mut |_, _| true), Err(Problem::InTheWay(_))));
        assert_eq!(fs::read_to_string(o.to.join("mine.txt")).unwrap(), "mine");
    }

    #[test]
    fn long_names_fit() {
        let (a, b) = (format!("{}1.txt", "ž".repeat(200)), format!("{}2.txt", "ž".repeat(200)));
        assert!(name_here(&a).len() <= 255 && name_here(&a).ends_with(".txt") && name_here(&a) != name_here(&b));
        assert_eq!(name_here("short.txt"), "short.txt");
    }
}
