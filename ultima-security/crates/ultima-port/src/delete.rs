//! Deletes Windows and gives its room to ProtOS. Runs with administrator rights and trusts nobody: it looks
//! itself whether everything is moved, what is on the disk, and what must stay.
//!
//! No partition is moved or made larger. The one Windows was on is emptied and joins the file system of
//! ProtOS, so there is no moment at which a power cut would hurt ProtOS.

use crate::moving::{self, Order, State};
use crate::windows::Windows;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const RESERVED: &str = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE";
const RECOVERY: &str = "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC";
const LINUX: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub device: String,
    /// The number of the partition, as `sfdisk` counts.
    pub number: u32,
    pub what: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub disk: String,
    pub windows: Part,
    /// Small partitions that only Windows used.
    pub helpers: Vec<Part>,
    /// Everything else on this disk stays as it is.
    pub stays: Vec<Part>,
    /// ProtOS is on the same disk: the room becomes a part of it. Otherwise it becomes a drive of its own.
    pub joins: bool,
    /// ProtOS is encrypted, so that drive is too. It does not join then: a mistake there could keep ProtOS from starting.
    pub encrypted: bool,
}

// ----------------------------------------------------------------- what the tools say

#[derive(Deserialize)]
struct Table {
    partitiontable: Partitions,
}
#[derive(Deserialize)]
struct Partitions {
    label: String,
    device: String,
    #[serde(default = "usual_sector")]
    sectorsize: u64,
    partitions: Vec<Row>,
}
#[derive(Deserialize)]
struct Row {
    node: String,
    size: u64,
    #[serde(rename = "type")]
    kind: String,
}
fn usual_sector() -> u64 {
    512
}

/// What is in a partition, from `blkid`.
pub type Contents<'a> = &'a dyn Fn(&str) -> String;

/// `table`: what `sfdisk --json` says about the disk. `ours`: the partitions ProtOS uses.
pub fn plan(table: &str, windows: &str, ours: &[String], contents: Contents<'_>) -> Result<Plan, String> {
    let t: Table = serde_json::from_str(table).map_err(|e| format!("The disk could not be understood: {e}"))?;
    let t = t.partitiontable;
    let mut found = Plan {
        disk: t.device.clone(),
        windows: Part { device: String::new(), number: 0, what: String::new(), bytes: 0 },
        helpers: Vec::new(),
        stays: Vec::new(),
        joins: t.partitions.iter().any(|p| ours.contains(&p.node)),
        encrypted: false,
    };
    for row in &t.partitions {
        let number = row.node.trim_start_matches(&t.device).trim_start_matches('p').parse().map_err(|_| format!("{} has a strange name.", row.node))?;
        let is_ours = ours.contains(&row.node);
        let content = contents(&row.node);
        let part = |what: &str| Part { device: row.node.clone(), number, what: what.into(), bytes: row.size * t.sectorsize };
        if row.node == windows {
            if is_ours || content != "ntfs" {
                return Err(format!("{windows} is not a partition with Windows."));
            }
            found.windows = part("Windows");
        } else if t.label == "gpt" && !is_ours && row.kind.eq_ignore_ascii_case(RESERVED) && content.is_empty() {
            found.helpers.push(part("Reserved by Windows"));
        } else if t.label == "gpt" && !is_ours && row.kind.eq_ignore_ascii_case(RECOVERY) && (content == "ntfs" || content.is_empty()) {
            found.helpers.push(part("Repair tools of Windows"));
        } else {
            found.stays.push(part(match content.as_str() {
                _ if is_ours => "ProtOS",
                "vfat" => "Start files",
                "ntfs" => "Files (Windows format)",
                _ => "Something else",
            }));
        }
    }
    if found.windows.number == 0 {
        return Err(format!("{windows} is not on {}.", found.disk));
    }
    // A second Windows on this disk needs them.
    if found.stays.iter().any(|p| p.what.starts_with("Files") && p.bytes > 20_000_000_000) {
        found.stays.append(&mut found.helpers);
    }
    Ok(found)
}

/// Is everything in ProtOS? `known`: how many files the person has been told will be lost.
pub fn all_is_moved(win: &Windows, orders: &[Order], known: usize) -> Result<(), String> {
    if orders.is_empty() {
        return Err("Nothing has been moved yet.".into());
    }
    if let Some(o) = orders.iter().find(|o| o.state != State::Moved) {
        return Err(format!("{} is still only in Windows.", o.name));
    }
    let found = crate::scan(win);
    if found.windows.not_shut_down {
        return Err("Windows was only paused. Start it, then choose Shut down while holding Shift.".into());
    }
    let places = found.people.iter().flat_map(|p| &p.places).chain(&found.elsewhere);
    for place in places {
        let Some(o) = orders.iter().find(|o| o.from == place.path) else {
            return Err(format!("{} ({}) is still only in Windows.", place.name, place.windows_path));
        };
        if moving::seen(&o.from) != o.seen {
            return Err(format!("{} has changed in Windows since it was moved. Move it again first.", place.name));
        }
        if o.to.symlink_metadata().is_err() {
            return Err(format!("{} is not in ProtOS any more ({}).", place.name, o.to.display()));
        }
    }
    let lost = orders.iter().map(Order::lost).sum::<usize>();
    if lost != known {
        return Err(format!("{lost} files could not be moved. Look at the list first."));
    }
    Ok(())
}

// --------------------------------------------------------------------------- doing it

pub fn tool(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn contents(device: &str) -> String {
    tool("blkid", &["-c", "/dev/null", "-o", "value", "-s", "TYPE", device]).unwrap_or_default().to_lowercase()
}

/// The partitions below a mounted folder, through encryption if there is one.
fn partitions_of(folder: &str) -> Vec<String> {
    let source = tool("findmnt", &["-nvo", "SOURCE", "-T", folder]).unwrap_or_default();
    let device = source.lines().next().unwrap_or_default();
    let mut all: Vec<String> = tool("lsblk", &["-snpro", "NAME,TYPE", device])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_suffix(" part").map(str::to_string))
        .collect();
    // A file system on more than one partition.
    let shown = tool("btrfs", &["filesystem", "show", folder]).unwrap_or_default();
    all.extend(shown.lines().filter_map(|l| l.split(" path ").nth(1)).map(|p| p.trim().to_string()));
    all
}

pub struct Asked<'a> {
    /// `/dev/sda3`
    pub windows: &'a str,
    /// A folder on the file system of ProtOS that can be written to.
    pub target: &'a str,
    pub orders: &'a [Order],
    pub known_lost: usize,
    /// Whose drive it becomes, if it becomes one.
    pub owner: (u32, u32),
    /// The folder with `fstab` and `crypttab`: `/etc`.
    pub etc: &'a Path,
}

pub fn look(windows: &str, target: &str) -> Result<Plan, String> {
    if contents(windows) == "bitlocker" {
        return Err("Windows is locked with BitLocker. Turn BitLocker off in Windows first.".into());
    }
    let disk = tool("lsblk", &["-dnpro", "PKNAME", windows])?;
    if tool("lsblk", &["-dnro", "RM,TRAN", &disk])?.split(' ').any(|v| v == "1" || v == "usb") {
        return Err("This Windows is on a USB drive.".into());
    }
    let mut ours = partitions_of(target);
    ours.extend(["/boot", "/boot/efi", "/sysroot"].iter().filter(|f| Path::new(f).is_dir()).flat_map(|f| partitions_of(f)));
    let mut found = plan(&tool("sfdisk", &["--json", &disk])?, windows, &ours, &contents)?;
    let device = tool("findmnt", &["-nvo", "SOURCE", "-T", target])?;
    found.encrypted = tool("lsblk", &["-snro", "TYPE", device.lines().next().unwrap_or_default()])?.lines().any(|l| l.trim() == "crypt");
    found.joins &= !found.encrypted && start_from_two(Path::new("/sysroot/ostree/deploy"));
    Ok(found)
}

/// What a version of ProtOS needs to start reliably when it lies on two partitions.
const TWO_PARTS: &str = "usr/lib/dracut/modules.d/91ultima-two-parts";

/// Can every version of ProtOS on this PC start from two partitions, the one to go back to as well?
/// `deploy`: the folder in which the versions are. Without one this is no installed ProtOS.
fn start_from_two(deploy: &Path) -> bool {
    let inside = |folder: &Path| -> Vec<PathBuf> { fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() };
    !deploy.is_dir() || inside(deploy).iter().flat_map(|system| inside(&system.join("deploy"))).all(|version| version.join(TWO_PARTS).is_dir())
}

/// The room as a drive called Storage that is there after every start.
fn storage(device: &str, asked: &Asked<'_>, encrypted: bool) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, chown};
    let text = |e: std::io::Error| e.to_string();
    // There can be one already, from a Windows on another disk.
    let fstab = fs::read_to_string(asked.etc.join("fstab")).unwrap_or_default();
    let name = std::iter::once("storage".to_string()).chain((2..).map(|n| format!("storage-{n}"))).find(|n| !fstab.contains(&format!("/var/mnt/{n} "))).unwrap_or_default();
    let mut from = device.to_string();
    if encrypted {
        // The key is on the encrypted disk of ProtOS: whoever can start ProtOS can read the drive, and nobody else.
        let keys = asked.etc.join("cryptsetup-keys.d");
        if !keys.is_dir() {
            fs::DirBuilder::new().mode(0o700).create(&keys).map_err(text)?;
        }
        let key = keys.join(format!("{name}.key"));
        let mut secret = [0u8; 64];
        std::io::Read::read_exact(&mut fs::File::open("/dev/urandom").map_err(text)?, &mut secret).map_err(text)?;
        let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o400).open(&key).map_err(text)?;
        std::io::Write::write_all(&mut file, &secret).and_then(|()| file.sync_all()).map_err(text)?;
        let key = key.to_string_lossy().into_owned();
        tool("cryptsetup", &["luksFormat", "--batch-mode", "--type", "luks2", device, &key])?;
        tool("cryptsetup", &["open", "--key-file", &key, device, &name])?;
        let uuid = tool("cryptsetup", &["luksUUID", device])?;
        add_line(&asked.etc.join("crypttab"), &format!("{name} UUID={uuid} {key} luks,discard,nofail"))?;
        from = format!("/dev/mapper/{name}");
    }
    tool("mkfs.btrfs", &["--force", "--quiet", "--label", "Storage", &from])?;
    {
        let new = Mounted::new(&from, "btrfs", "rw")?;
        chown(&new.0, Some(asked.owner.0), Some(asked.owner.1)).map_err(text)?;
    }
    let uuid = tool("blkid", &["-c", "/dev/null", "-o", "value", "-s", "UUID", &from])?;
    let at = format!("/var/mnt/{name}");
    fs::create_dir_all(&at).map_err(text)?;
    add_line(&asked.etc.join("fstab"), &format!("UUID={uuid} {at} btrfs compress=zstd:1,nofail,x-systemd.device-timeout=30,x-gvfs-show,x-gvfs-name=Storage 0 0"))?;
    let _ = tool("restorecon", &["-R", &at, &asked.etc.join("cryptsetup-keys.d").to_string_lossy()]);
    // A late message that the partition was gone for a moment makes systemd close the drive again, so all of them come first.
    let _ = tool("udevadm", &["trigger", "--action=change", &format!("--name-match={from}")]);
    let _ = tool("udevadm", &["settle", "--timeout=10"]);
    let _ = tool("systemctl", &["daemon-reload"]);
    // If this does not work now, it does at the next start.
    for _ in 0..10 {
        let _ = tool("mount", &["-t", "btrfs", &from, &at]);
        std::thread::sleep(std::time::Duration::from_millis(500));
        if crate::attach::is_mounted(Path::new(&at)) {
            break;
        }
    }
    let _ = tool("restorecon", &[&at]);
    Ok(())
}

fn add_line(file: &Path, line: &str) -> Result<(), String> {
    let mut all = fs::read_to_string(file).unwrap_or_default();
    if !all.is_empty() && !all.ends_with('\n') {
        all.push('\n');
    }
    all.push_str(line);
    all.push('\n');
    fs::write(file, all).map_err(|e| format!("{}: {e}", file.display()))
}

/// Mounted for a moment, only for reading.
pub struct Mounted(pub PathBuf);

impl Mounted {
    pub fn new(device: &str, kind: &str, how: &str) -> Result<Self, String> {
        let at = PathBuf::from(format!("/run/ultima-port-{}-{kind}", std::process::id()));
        fs::create_dir_all(&at).map_err(|e| e.to_string())?;
        let mounted = Self(at);
        tool("mount", &["-t", kind, "-o", how, device, &mounted.0.to_string_lossy()])?;
        Ok(mounted)
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        let _ = tool("umount", &[&self.0.to_string_lossy()]);
        let _ = fs::remove_dir(&self.0);
    }
}

/// The lists have the paths of the place where the person's session had mounted Windows.
fn same_place(orders: &[Order], old: &Path, new: &Path) -> Vec<Order> {
    let mut all = orders.to_vec();
    for o in &mut all {
        if let Ok(rest) = o.from.strip_prefix(old) {
            o.from = new.join(rest);
        }
    }
    all
}

pub fn run(asked: &Asked<'_>, say: &mut dyn FnMut(&str)) -> Result<Plan, String> {
    let found = look(asked.windows, asked.target)?;
    {
        say("Checking that everything is in ProtOS");
        let places = tool("findmnt", &["-nro", "TARGET", "-S", asked.windows]).unwrap_or_default();
        let mounted = Mounted::new(asked.windows, "ntfs3", "ro,nosuid,nodev,noexec")?;
        let win = Windows::open(&mounted.0, &[])?;
        let mut orders = asked.orders.to_vec();
        for old in places.lines() {
            orders = same_place(&orders, Path::new(&old.replace("\\x20", " ")), &mounted.0);
        }
        // Places on other disks stay where they are.
        orders.retain(|o| o.from.starts_with(&mounted.0) || o.state != State::Moved);
        all_is_moved(&win, &orders, asked.known_lost)?;
    }

    // From here on it is wanted, checked, and Windows goes. First whatever leads to it, then itself.
    say("Closing Windows' files");
    if let Some(p) = crate::attach::partitions().iter().find(|p| p.device == asked.windows) {
        crate::attach::detach(Some(p))?;
    }
    for place in tool("findmnt", &["-nro", "TARGET", "-S", asked.windows]).unwrap_or_default().lines() {
        tool("umount", &[&place.replace("\\x20", " ")]).map_err(|_| "A file or program from Windows is still open. Close it and try again.".to_string())?;
    }
    say("Taking Windows out of the start menu");
    for part in found.stays.iter().filter(|p| contents(&p.device) == "vfat") {
        let uuid = tool("blkid", &["-c", "/dev/null", "-o", "value", "-s", "PARTUUID", &part.device]).unwrap_or_default().to_lowercase();
        let entries = tool("efibootmgr", &[]).unwrap_or_default();
        for line in entries.lines().filter(|l| l.contains("Windows Boot Manager") && !uuid.is_empty() && l.to_lowercase().contains(&uuid)) {
            if let Some(number) = line.get(4..8).filter(|n| n.chars().all(|c| c.is_ascii_hexdigit())) {
                let _ = tool("efibootmgr", &["--quiet", "--delete-bootnum", "--bootnum", number]);
            }
        }
        let start = Mounted::new(&part.device, "vfat", "rw")?;
        let microsoft = start.0.join("EFI/Microsoft");
        if microsoft.is_dir() {
            fs::remove_dir_all(&microsoft).map_err(|e| format!("The start files of Windows could not be deleted: {e}"))?;
        }
    }
    say("Deleting Windows");
    for part in found.helpers.iter().chain([&found.windows]) {
        tool("wipefs", &["--all", "--force", &part.device])?;
    }
    for part in &found.helpers {
        // The room is small and stays free. The kernel is told, because the disk is in use.
        tool("sfdisk", &["--quiet", "--no-reread", "--force", "--delete", &found.disk, &part.number.to_string()])?;
        let _ = tool("partx", &["--delete", "--nr", &part.number.to_string(), &found.disk]);
    }
    let kind = if tool("blkid", &["-c", "/dev/null", "-o", "value", "-s", "PTTYPE", &found.disk]).is_ok_and(|t| t == "dos") { "83" } else { LINUX };
    tool("sfdisk", &["--quiet", "--no-reread", "--force", "--part-type", &found.disk, &found.windows.number.to_string(), kind])?;
    // The disk is read anew after this. The partition is gone for a moment, and a drive opened too early is closed again.
    let _ = tool("udevadm", &["settle", "--timeout=10"]);
    say("Giving the room to ProtOS");
    if found.joins {
        tool("btrfs", &["device", "add", "--force", &found.windows.device, asked.target])?;
    } else {
        storage(&found.windows.device, asked, found.encrypted)?;
    }
    let _ = tool("sync", &[]);
    let menu = "/usr/libexec/ultima/ultima-start-menu";
    if Path::new(menu).exists() {
        let _ = tool(menu, &[]);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISK: &str = r#"{"partitiontable":{"label":"gpt","id":"X","device":"/dev/nvme0n1","unit":"sectors","sectorsize":512,"partitions":[
      {"node":"/dev/nvme0n1p1","start":2048,"size":204800,"type":"C12A7328-F81F-11D2-BA4B-00A0C93EC93B"},
      {"node":"/dev/nvme0n1p2","start":206848,"size":32768,"type":"E3C9E316-0B5C-4DB8-817D-F92DF00215AE"},
      {"node":"/dev/nvme0n1p3","start":239616,"size":200000000,"type":"EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"},
      {"node":"/dev/nvme0n1p4","start":300000000,"size":1500000,"type":"DE94BBA4-06D1-4D40-A16A-BFD50179D6AC"},
      {"node":"/dev/nvme0n1p5","start":310000000,"size":4194304,"type":"0FC63DAF-8483-4772-8E79-3D69D8477DE4"},
      {"node":"/dev/nvme0n1p6","start":320000000,"size":200000000,"type":"0FC63DAF-8483-4772-8E79-3D69D8477DE4"}]}}"#;

    #[test]
    fn an_older_version_that_cannot_start_from_two_partitions_keeps_them_apart() {
        let deploy = std::env::temp_dir().join(format!("ultima-two-{}", std::process::id()));
        assert!(start_from_two(&deploy));
        let versions = deploy.join("default/deploy");
        fs::create_dir_all(versions.join("new.0").join(TWO_PARTS)).unwrap();
        fs::write(versions.join("new.0.origin"), "").unwrap();
        assert!(start_from_two(&deploy));
        fs::create_dir_all(versions.join("old.0/usr")).unwrap();
        assert!(!start_from_two(&deploy));
        fs::remove_dir_all(&deploy).unwrap();
    }

    fn is(device: &str) -> String {
        match device {
            "/dev/nvme0n1p1" => "vfat",
            "/dev/nvme0n1p3" | "/dev/nvme0n1p4" => "ntfs",
            "/dev/nvme0n1p5" => "ext4",
            "/dev/nvme0n1p6" => "btrfs",
            _ => "",
        }
        .into()
    }

    #[test]
    fn only_windows_goes() {
        let ours = ["/dev/nvme0n1p1", "/dev/nvme0n1p5", "/dev/nvme0n1p6"].map(String::from);
        let p = plan(DISK, "/dev/nvme0n1p3", &ours, &is).unwrap();
        assert_eq!((p.windows.number, p.joins), (3, true));
        assert_eq!(p.helpers.iter().map(|h| h.number).collect::<Vec<_>>(), [2, 4]);
        assert_eq!(p.stays.iter().map(|h| h.number).collect::<Vec<_>>(), [1, 5, 6]);
    }

    #[test]
    fn it_refuses_anything_else() {
        let ours = ["/dev/nvme0n1p6".to_string()];
        for wrong in ["/dev/nvme0n1p6", "/dev/nvme0n1p1", "/dev/nvme0n1p2", "/dev/nvme0n1p9", "/dev/nvme0n1"] {
            assert!(plan(DISK, wrong, &ours, &is).is_err(), "{wrong}");
        }
    }
}
