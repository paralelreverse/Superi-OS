//! Finding USB drives with `lsblk --json`, and mounting them with `udisksctl`.

use crate::command::CommandSpec;
use serde::Serialize;
use serde_json::Value;

/// A filesystem on a block device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drive {
    pub device: String,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub fstype: Option<String>,
    pub mountpoint: Option<String>,
    pub size: Option<u64>,
    pub avail: Option<u64>,
    /// USB, hot-pluggable or removable media.
    pub removable: bool,
}

impl Drive {
    /// The label, or the device name (`sdb1`).
    pub fn display_name(&self) -> String {
        match &self.label {
            Some(l) if !l.is_empty() => l.clone(),
            _ => self
                .device
                .rsplit('/')
                .next()
                .unwrap_or(&self.device)
                .to_string(),
        }
    }

    /// Filesystems a borg repository can live on.
    pub fn usable_for_backup(&self) -> bool {
        match self.fstype.as_deref() {
            None => false,
            Some(fs) => !matches!(
                fs,
                "iso9660" | "udf" | "squashfs" | "swap" | "crypto_LUKS" | "LVM2_member" | "linux_raid_member"
            ),
        }
    }
}

/// Smaller ones are the start partitions of sticks, not places for files.
const SMALLEST: u64 = 1_000_000_000;

/// Only removable filesystems that could hold a backup.
pub fn backup_candidates(drives: &[Drive]) -> Vec<Drive> {
    drives
        .iter()
        .filter(|d| d.removable && d.usable_for_backup() && d.size.is_none_or(|s| s >= SMALLEST))
        .cloned()
        .collect()
}

pub fn find_by_uuid<'a>(drives: &'a [Drive], uuid: &str) -> Option<&'a Drive> {
    drives.iter().find(|d| d.uuid.as_deref() == Some(uuid))
}

pub fn lsblk_command() -> CommandSpec {
    CommandSpec::new("lsblk").args([
        "--json",
        "--bytes",
        "--output",
        "NAME,PATH,LABEL,UUID,FSTYPE,MOUNTPOINT,FSAVAIL,SIZE,TRAN,HOTPLUG,RM",
    ])
}

/// Mounts a removable filesystem as the user, the way the file manager does.
/// `None` for anything that does not look like a block device path.
pub fn udisks_mount_command(device: &str) -> Option<CommandSpec> {
    let name = device.strip_prefix("/dev/")?;
    let safe = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | ':'))
        && !name.contains("..");
    safe.then(|| {
        CommandSpec::new("udisksctl").args(["mount", "--block-device", device, "--no-user-interaction"])
    })
}

fn as_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        Some(Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn as_u64(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn as_string(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn walk(node: &Value, parent_removable: bool, out: &mut Vec<Drive>) {
    let removable = parent_removable
        || as_bool(node.get("hotplug"))
        || as_bool(node.get("rm"))
        || node.get("tran").and_then(Value::as_str) == Some("usb");
    let device = as_string(node.get("path")).or_else(|| as_string(node.get("name")).map(|n| format!("/dev/{n}")));
    let fstype = as_string(node.get("fstype"));
    if let (Some(device), Some(_)) = (&device, &fstype) {
        out.push(Drive {
            device: device.clone(),
            label: as_string(node.get("label")),
            uuid: as_string(node.get("uuid")),
            fstype: fstype.clone(),
            mountpoint: as_string(node.get("mountpoint")),
            size: as_u64(node.get("size")),
            avail: as_u64(node.get("fsavail")),
            removable,
        });
    }
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            walk(child, removable, out);
        }
    }
}

/// Every filesystem `lsblk` reports. Partitions inherit "removable" from their disk.
pub fn parse_lsblk(json: &str) -> Result<Vec<Drive>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("unexpected lsblk output: {e}"))?;
    let mut out = Vec::new();
    if let Some(devices) = root.get("blockdevices").and_then(Value::as_array) {
        for dev in devices {
            walk(dev, false, &mut out);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LSBLK: &str = r#"{
       "blockdevices": [
          {"name": "nvme0n1", "path": "/dev/nvme0n1", "label": null, "uuid": null, "fstype": null,
           "mountpoint": null, "fsavail": null, "size": 512110190592, "tran": "nvme", "hotplug": false, "rm": false,
           "children": [
              {"name": "nvme0n1p1", "path": "/dev/nvme0n1p1", "label": null, "uuid": "AAAA-BBBB", "fstype": "vfat",
               "mountpoint": "/boot/efi", "fsavail": 600000000, "size": 629145600, "tran": null, "hotplug": false, "rm": false},
              {"name": "nvme0n1p3", "path": "/dev/nvme0n1p3", "label": "fedora", "uuid": "c0ffee00-0000-4000-8000-000000000001",
               "fstype": "btrfs", "mountpoint": "/sysroot", "fsavail": 300000000000, "size": 510000000000, "tran": null,
               "hotplug": false, "rm": false}
           ]},
          {"name": "sda", "path": "/dev/sda", "label": null, "uuid": null, "fstype": null, "mountpoint": null,
           "fsavail": null, "size": 1000204886016, "tran": "usb", "hotplug": true, "rm": false,
           "children": [
              {"name": "sda1", "path": "/dev/sda1", "label": "Backup_SSD", "uuid": "1A2B-3C4D", "fstype": "exfat",
               "mountpoint": "/run/media/me/Backup_SSD", "fsavail": "920000000000", "size": "1000202273280",
               "tran": null, "hotplug": "1", "rm": "0"}
           ]},
          {"name": "sdb", "path": "/dev/sdb", "label": "Stick", "uuid": "5E6F-7A8B", "fstype": "vfat",
           "mountpoint": null, "fsavail": null, "size": 16000000000, "tran": "usb", "hotplug": true, "rm": true},
          {"name": "sr0", "path": "/dev/sr0", "label": "DVD", "uuid": "2026-01-01", "fstype": "iso9660",
           "mountpoint": null, "fsavail": null, "size": 4000000000, "tran": "sata", "hotplug": false, "rm": true}
       ]
    }"#;

    #[test]
    fn parses_tree_and_inherits_removable() {
        let drives = parse_lsblk(LSBLK).unwrap();
        assert_eq!(drives.len(), 5);
        let ssd = find_by_uuid(&drives, "1A2B-3C4D").unwrap();
        assert!(ssd.removable);
        assert_eq!(ssd.display_name(), "Backup_SSD");
        assert_eq!(ssd.avail, Some(920_000_000_000));
        assert_eq!(ssd.mountpoint.as_deref(), Some("/run/media/me/Backup_SSD"));
        let root = find_by_uuid(&drives, "c0ffee00-0000-4000-8000-000000000001").unwrap();
        assert!(!root.removable);
    }

    #[test]
    fn candidates_are_removable_usable_filesystems() {
        let drives = parse_lsblk(LSBLK).unwrap();
        let names: Vec<String> = backup_candidates(&drives).iter().map(Drive::display_name).collect();
        assert_eq!(names, ["Backup_SSD", "Stick"]);
        let mut small = find_by_uuid(&drives, "5E6F-7A8B").unwrap().clone();
        small.size = Some(26_000_000);
        assert!(backup_candidates(&[small]).is_empty());
    }

    #[test]
    fn bad_json() {
        assert!(parse_lsblk("nope").is_err());
        assert!(parse_lsblk("{}").unwrap().is_empty());
    }

    #[test]
    fn display_name_falls_back_to_device() {
        let d = Drive {
            device: "/dev/sdc1".into(),
            label: None,
            uuid: None,
            fstype: Some("ext4".into()),
            mountpoint: None,
            size: None,
            avail: None,
            removable: true,
        };
        assert_eq!(d.display_name(), "sdc1");
    }

    #[test]
    fn mount_command_validates_device() {
        assert_eq!(
            udisks_mount_command("/dev/sdb").unwrap().args,
            ["mount", "--block-device", "/dev/sdb", "--no-user-interaction"]
        );
        assert!(udisks_mount_command("/dev/disk/by-uuid/1A2B-3C4D").is_some());
        assert!(udisks_mount_command("sdb").is_none());
        assert!(udisks_mount_command("/dev/../etc/shadow").is_none());
        assert!(udisks_mount_command("/dev/sdb; reboot").is_none());
        assert!(udisks_mount_command("/dev/").is_none());
    }
}
