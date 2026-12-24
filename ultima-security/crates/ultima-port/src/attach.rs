//! Attaches the disk with Windows, for reading only and at the same place after every start: shortcuts and
//! programs lead there. Other partitions of that Windows come along under the letters they have there.

use crate::delete::{tool, Mounted};
use crate::windows::Windows;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const PLACE: &str = "/var/mnt/windows";
const TABLE: &str = "/etc/fstab";
/// Marks the lines that are ours.
const MARK: &str = "x-protos.windows";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Partition {
    pub device: String,
    /// `ntfs`, `bitlocker`, …
    pub content: String,
    pub bytes: u64,
    pub uuid: String,
    pub part_uuid: String,
    /// Where it begins, in bytes. Old disks have no other name for their partitions.
    pub start: u64,
    pub outside: bool,
}

#[derive(Deserialize)]
struct Tree {
    blockdevices: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    name: String,
    #[serde(default)]
    fstype: Option<String>,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    partuuid: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    /// In pieces of 512 bytes, whatever the disk uses itself.
    #[serde(default)]
    start: Option<u64>,
    #[serde(default)]
    rm: Option<bool>,
    #[serde(default)]
    tran: Option<String>,
    #[serde(default)]
    children: Vec<Node>,
}

fn read_tree(json: &str) -> Vec<Partition> {
    fn walk(node: &Node, outside: bool, all: &mut Vec<Partition>) {
        let outside = outside || node.rm == Some(true) || node.tran.as_deref() == Some("usb");
        let text = |t: &Option<String>| t.clone().unwrap_or_default().to_lowercase();
        if node.fstype.is_some() {
            all.push(Partition {
                device: node.name.clone(),
                content: text(&node.fstype),
                bytes: node.size.unwrap_or(0),
                uuid: node.uuid.clone().unwrap_or_default(),
                part_uuid: text(&node.partuuid),
                start: node.start.unwrap_or(0) * 512,
                outside,
            });
        }
        node.children.iter().for_each(|c| walk(c, outside, all));
    }
    let mut all = Vec::new();
    if let Ok(tree) = serde_json::from_str::<Tree>(json) {
        tree.blockdevices.iter().for_each(|n| walk(n, false, &mut all));
    }
    all
}

/// Works without administrator rights.
pub fn partitions() -> Vec<Partition> {
    read_tree(&tool("lsblk", &["-Jbpo", "NAME,FSTYPE,UUID,PARTUUID,SIZE,START,RM,TRAN"]).unwrap_or_default())
}

/// Which partition has which letter, as Windows has written it down.
fn letters(win: &Windows, all: &[Partition]) -> BTreeMap<char, Partition> {
    let mut found = BTreeMap::new();
    for value in win.system.as_ref().and_then(|s| s.key("MountedDevices")).map(|k| k.values()).unwrap_or_default() {
        let Some(letter) = value.name.strip_prefix(r"\DosDevices\").and_then(|l| l.strip_suffix(':')).and_then(|l| l.chars().next()) else {
            continue;
        };
        if let Some(p) = all.iter().find(|p| is_it(p, &value.data)) {
            found.insert(letter.to_ascii_uppercase(), p.clone());
        }
    }
    found
}

fn is_it(p: &Partition, data: &[u8]) -> bool {
    if let Some(id) = data.strip_prefix(b"DMIO:ID:").filter(|i| i.len() == 16) {
        // Windows writes the first three groups backwards.
        let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
        let hex: String = order.iter().map(|n| format!("{:02x}", id[*n])).collect();
        return p.part_uuid.replace('-', "") == hex;
    }
    // Old disks: the number of the disk, and where the partition begins.
    let (Some(disk), Some(start)) = (data.get(..4), data.get(4..12)) else { return false };
    let disk = format!("{:08x}-", u32::from_le_bytes(disk.try_into().unwrap_or_default()));
    data.len() == 12 && p.part_uuid.starts_with(&disk) && p.start == u64::from_le_bytes(start.try_into().unwrap_or_default())
}

fn line(p: &Partition, at: &str, name: &str, uid: u32, gid: u32) -> String {
    let name = name.replace(' ', "%20");
    format!(
        "UUID={} {at} ntfs3 ro,nosuid,nodev,nofail,uid={uid},gid={gid},umask=077,x-systemd.device-timeout=10s,x-gvfs-show,x-gvfs-name={name},{MARK} 0 0",
        p.uuid
    )
}

fn write_table(table: &str, lines: &[String]) -> Result<(), String> {
    let old = fs::read_to_string(table).unwrap_or_default();
    let mut new: String = old.lines().filter(|l| !l.contains(MARK)).map(|l| format!("{l}\n")).collect();
    lines.iter().for_each(|l| new += &format!("{l}\n"));
    if new == old {
        return Ok(());
    }
    let next = format!("{table}.protos");
    let done = fs::write(&next, new).and_then(|()| fs::File::open(&next)?.sync_all()).and_then(|()| fs::rename(&next, table));
    done.map_err(|e| format!("The list of disks could not be written: {e}"))
}

/// The places that are ours in the list of disks: letter and folder.
pub fn attached() -> BTreeMap<char, PathBuf> {
    let table = fs::read_to_string(TABLE).unwrap_or_default();
    let places = table.lines().filter(|l| l.contains(MARK)).filter_map(|l| l.split_whitespace().nth(1));
    places
        .map(|p| (p.strip_prefix(PLACE).and_then(|r| r.strip_prefix('-')).and_then(|l| l.chars().next()).unwrap_or('c').to_ascii_uppercase(), PathBuf::from(p)))
        .collect()
}

/// The folders where these partitions belong, C first.
pub fn attach(uid: u32, gid: u32) -> Result<BTreeMap<char, PathBuf>, String> {
    let all = partitions();
    let inside: Vec<_> = all.iter().filter(|p| !p.outside && p.content == "ntfs").cloned().collect();
    let mut chosen = None;
    for p in &inside {
        // Somebody has opened it in Files already. It cannot be open twice in different ways.
        for place in tool("findmnt", &["-nro", "TARGET", "-S", &p.device]).unwrap_or_default().lines() {
            tool("umount", &[&place.replace("\\x20", " ")]).map_err(|_| "A file on the Windows disk is open. Close it and try again.".to_string())?;
        }
        let Ok(mounted) = Mounted::new(&p.device, "ntfs3", "ro,nosuid,nodev,noexec") else { continue };
        if let Ok(win) = Windows::open(&mounted.0, &[]) {
            chosen = Some((p.clone(), letters(&win, &inside)));
            break;
        }
    }
    let Some((c, mut drives)) = chosen else {
        return Err(if all.iter().any(|p| p.content == "bitlocker") {
            "Windows is locked with BitLocker. Start Windows, search for \"Manage BitLocker\" and turn it off. When it is done, come back.".into()
        } else {
            "There is no Windows on this PC.".into()
        });
    };
    drives.retain(|_, p| p.device != c.device);
    let mut places: Vec<(char, Partition, String, String)> = vec![('C', c, PLACE.into(), "Windows".into())];
    places.extend(drives.into_iter().map(|(l, p)| (l, p, format!("{PLACE}-{}", l.to_ascii_lowercase()), format!("Windows ({l})"))));
    let lines: Vec<String> = places.iter().map(|(_, p, at, name)| line(p, at, name, uid, gid)).collect();
    for (_, _, at, _) in &places {
        fs::create_dir_all(at).map_err(|e| e.to_string())?;
    }
    write_table(TABLE, &lines)?;
    let _ = tool("systemctl", &["daemon-reload"]);
    for (_, _, at, _) in &places {
        if !is_mounted(Path::new(at)) {
            tool("mount", &[at]).map_err(|e| format!("The Windows disk could not be opened: {e}"))?;
        }
    }
    Ok(places.into_iter().map(|(l, _, at, _)| (l, at.into())).collect())
}

pub fn is_mounted(at: &Path) -> bool {
    tool("findmnt", &["-nro", "TARGET", "--mountpoint", &at.to_string_lossy()]).is_ok()
}

/// Forgets the places again. `only`: just this partition.
pub fn detach(only: Option<&Partition>) -> Result<(), String> {
    let table = fs::read_to_string(TABLE).unwrap_or_default();
    let ours = |l: &&str| l.contains(MARK);
    let goes = |l: &&str| only.is_none_or(|p| l.contains(&format!("UUID={} ", p.uuid)));
    for at in table.lines().filter(ours).filter(goes).filter_map(|l| l.split_whitespace().nth(1)) {
        if is_mounted(Path::new(at)) {
            tool("umount", &[at]).map_err(|_| "A file or program from Windows is still open. Close it and try again.".to_string())?;
        }
        // Only an empty folder can be removed like this.
        let _ = fs::remove_dir(at);
    }
    let rest: Vec<String> = table.lines().filter(ours).filter(|l| !goes(l)).map(str::to_string).collect();
    write_table(TABLE, &rest)?;
    let _ = tool("systemctl", &["daemon-reload"]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &str = r#"{"blockdevices":[
      {"name":"/dev/sda","fstype":null,"uuid":null,"partuuid":null,"size":500000000000,"start":null,"rm":false,"tran":"sata","children":[
        {"name":"/dev/sda1","fstype":"vfat","uuid":"AA-BB","partuuid":"11111111-2222-3333-4444-555566667777","size":104857600,"start":2048,"rm":false,"tran":null},
        {"name":"/dev/sda3","fstype":"ntfs","uuid":"0123456789ABCDEF","partuuid":"24f74431-af83-4a51-9b7c-0d1e2f304050","size":300000000000,"start":239616,"rm":false,"tran":null}]},
      {"name":"/dev/sdb","fstype":null,"uuid":null,"partuuid":null,"size":1000,"start":null,"rm":false,"tran":"usb","children":[
        {"name":"/dev/sdb1","fstype":"ntfs","uuid":"77","partuuid":"a1b2c3d4-01","size":1000,"start":2048,"rm":false,"tran":null}]}]}"#;

    #[test]
    fn finds_partitions_and_their_letters() {
        let all = read_tree(TREE);
        assert_eq!(all.iter().map(|p| (p.device.as_str(), p.outside)).collect::<Vec<_>>(), [("/dev/sda1", false), ("/dev/sda3", false), ("/dev/sdb1", true)]);
        let mut new = b"DMIO:ID:".to_vec();
        new.extend([0x31, 0x44, 0xf7, 0x24, 0x83, 0xaf, 0x51, 0x4a, 0x9b, 0x7c, 0x0d, 0x1e, 0x2f, 0x30, 0x40, 0x50]);
        assert!(is_it(&all[1], &new) && !is_it(&all[0], &new));
        let mut old = 0xa1b2_c3d4u32.to_le_bytes().to_vec();
        old.extend((2048u64 * 512).to_le_bytes());
        assert!(is_it(&all[2], &old) && !is_it(&all[1], &old) && !is_it(&all[1], b"_??_USBSTOR#x"));
    }

    #[test]
    fn the_table_keeps_what_others_wrote() {
        let file = std::env::temp_dir().join(format!("ultima-port-fstab-{}", std::process::id()));
        let at = file.to_string_lossy().into_owned();
        fs::write(&file, "# mine\nUUID=1 / btrfs defaults 0 0\n").unwrap();
        let p = read_tree(TREE).remove(1);
        write_table(&at, &[line(&p, PLACE, "Windows (D)", 1000, 1000)]).unwrap();
        write_table(&at, &[line(&p, PLACE, "Windows", 1000, 1000)]).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# mine\nUUID=1 /") && text.matches(MARK).count() == 1 && text.contains("ntfs3 ro,"));
        write_table(&at, &[]).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "# mine\nUUID=1 / btrfs defaults 0 0\n");
        let _ = fs::remove_file(file);
    }
}
