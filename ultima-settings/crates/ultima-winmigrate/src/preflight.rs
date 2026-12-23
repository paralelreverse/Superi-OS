//! BitLocker (`-FVE-FS-`), NTFS, Fast Startup (`hiberfil.sys`), and mount-mode
//! pre-flight checks before accessing any dual-boot Windows partition.

use crate::WinMigrateError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BootSectorKind {
    BitLockerFve,
    Ntfs,
    ExFat,
    Fat32,
    Unknown,
}

/// Inspects the first boot sector bytes for NTFS / BitLocker / FAT signatures.
pub fn detect_boot_sector_kind(sector: &[u8]) -> BootSectorKind {
    if sector.len() >= 11 {
        let oem = &sector[3..11];
        if oem == b"-FVE-FS-" {
            return BootSectorKind::BitLockerFve;
        }
        if oem == b"NTFS    " {
            return BootSectorKind::Ntfs;
        }
        if oem == b"EXFAT   " {
            return BootSectorKind::ExFat;
        }
    }
    if sector.len() >= 90 && &sector[82..90] == b"FAT32   " {
        return BootSectorKind::Fat32;
    }
    BootSectorKind::Unknown
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MountFlag {
    ReadOnly,
    ReadWrite,
    Unmounted,
}

/// Parses `/proc/mounts` to determine whether `device_path` is mounted `ro` or `rw`.
pub fn parse_proc_mounts_flag(proc_mounts: &str, device_path: &str) -> MountFlag {
    for line in proc_mounts.lines() {
        let mut parts = line.split_whitespace();
        let (Some(dev), Some(_mnt), Some(_fs), Some(opts)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if dev == device_path {
            for opt in opts.split(',') {
                if opt == "ro" {
                    return MountFlag::ReadOnly;
                }
                if opt == "rw" {
                    return MountFlag::ReadWrite;
                }
            }
        }
    }
    MountFlag::Unmounted
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartitionInfo {
    pub name: String,
    pub path: String,
    pub fstype: Option<String>,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub parttype: Option<String>,
    pub size_bytes: u64,
    pub mountpoint: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LsblkOutput {
    #[serde(default)]
    blockdevices: Vec<LsblkNode>,
}

#[derive(Debug, Deserialize)]
struct LsblkNode {
    name: String,
    path: Option<String>,
    fstype: Option<String>,
    label: Option<String>,
    uuid: Option<String>,
    parttype: Option<String>,
    size: Option<serde_json::Value>,
    mountpoint: Option<String>,
    model: Option<String>,
    #[serde(default)]
    children: Vec<LsblkNode>,
}

fn flatten_lsblk_nodes(nodes: Vec<LsblkNode>, out: &mut Vec<PartitionInfo>) {
    for node in nodes {
        let size_bytes = match &node.size {
            Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0),
            Some(serde_json::Value::String(s)) => s.parse::<u64>().unwrap_or(0),
            _ => 0,
        };
        let path = node
            .path
            .clone()
            .unwrap_or_else(|| format!("/dev/{}", node.name));
        let children = node.children;
        out.push(PartitionInfo {
            name: node.name,
            path,
            fstype: node.fstype,
            label: node.label,
            uuid: node.uuid,
            parttype: node.parttype,
            size_bytes,
            mountpoint: node.mountpoint,
            model: node.model,
        });
        flatten_lsblk_nodes(children, out);
    }
}

/// Parses `lsblk -J -b -o NAME,PATH,FSTYPE,LABEL,UUID,PARTTYPE,SIZE,MOUNTPOINT,MODEL`.
pub fn parse_lsblk_json(raw: &str) -> Result<Vec<PartitionInfo>, WinMigrateError> {
    let parsed: LsblkOutput = serde_json::from_str(raw)?;
    let mut flat = Vec::new();
    flatten_lsblk_nodes(parsed.blockdevices, &mut flat);
    Ok(flat)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreflightStatus {
    ReadyReadOnly,
    BitLockerLocked,
    FastStartupHibernated,
    MountedReadWriteWarning,
    NoWindowsPartitionFound,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountedRootProbe {
    pub has_hiberfil: bool,
    pub has_windows_dir: bool,
    pub has_users_dir: bool,
}

pub fn inspect_mounted_windows_root(root: &Path) -> MountedRootProbe {
    let mut has_hiberfil = false;
    let mut has_windows_dir = false;
    let mut has_users_dir = false;

    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name == "hiberfil.sys" {
                has_hiberfil = true;
            } else if name == "windows" {
                let sys32 = entry.path().join("System32");
                let sys32_lo = entry.path().join("system32");
                has_windows_dir = sys32.is_dir() || sys32_lo.is_dir() || entry.path().is_dir();
            } else if name == "users" && entry.path().is_dir() {
                has_users_dir = true;
            }
        }
    }

    MountedRootProbe {
        has_hiberfil,
        has_windows_dir,
        has_users_dir,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsPartitionCheck {
    pub device: String,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub size_bytes: u64,
    pub fstype: String,
    pub mountpoint: Option<String>,
    pub mount_flag: MountFlag,
    pub bitlocker_detected: bool,
    pub has_hiberfil: bool,
    pub has_windows_dir: bool,
    pub has_users_dir: bool,
    pub status: PreflightStatus,
    pub remediation_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub overall_status: PreflightStatus,
    pub windows_partitions: Vec<WindowsPartitionCheck>,
    pub notes: Vec<String>,
}

fn is_candidate_windows_partition(p: &PartitionInfo) -> bool {
    let fs = p.fstype.as_deref().unwrap_or("").to_ascii_lowercase();
    if fs == "ntfs" || fs == "bitlocker" || fs == "crypto_luks" {
        return fs != "crypto_luks"
            || p.label
                .as_deref()
                .map(|l| l.to_ascii_lowercase().contains("windows"))
                .unwrap_or(false);
    }
    // Microsoft Basic Data Partition GUID
    if p.parttype
        .as_deref()
        .map(|g| g.eq_ignore_ascii_case("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7"))
        .unwrap_or(false)
        && fs != "vfat"
        && fs != "fat32"
        && fs != "exfat"
    {
        return true;
    }
    false
}

/// Evaluates all discovered partitions against `/proc/mounts` and mounted probes
/// to produce a non-destructive pre-flight report.
pub fn evaluate_preflight<F, B>(
    partitions: &[PartitionInfo],
    proc_mounts: &str,
    mounted_probe: F,
    boot_sector_probe: B,
) -> PreflightReport
where
    F: Fn(&Path) -> MountedRootProbe,
    B: Fn(&str) -> BootSectorKind,
{
    let mut checks = Vec::new();

    for p in partitions {
        if !is_candidate_windows_partition(p) {
            continue;
        }
        let fs_raw = p.fstype.clone().unwrap_or_else(|| "unknown".into());
        let mount_flag = parse_proc_mounts_flag(proc_mounts, &p.path);
        let bitlocker_detected = fs_raw.eq_ignore_ascii_case("bitlocker")
            || boot_sector_probe(&p.path) == BootSectorKind::BitLockerFve;

        let probe = match &p.mountpoint {
            Some(mp) if !mp.is_empty() => mounted_probe(Path::new(mp)),
            _ => MountedRootProbe {
                has_hiberfil: false,
                has_windows_dir: false,
                has_users_dir: false,
            },
        };

        let mut remediation = Vec::new();
        let status = if bitlocker_detected {
            remediation.push(format!(
                "Unlock BitLocker read-only using your 48-digit recovery key: sudo cryptsetup bitlkOpen {} windows-ro --readonly",
                p.path
            ));
            remediation.push("Then mount /dev/mapper/windows-ro read-only before running migration.".into());
            PreflightStatus::BitLockerLocked
        } else if probe.has_hiberfil {
            remediation.push("Windows Fast Startup / Hibernation state detected (hiberfil.sys present).".into());
            remediation.push("Boot into Windows, run `powercfg /h off` in an admin prompt, and choose Restart (not Shut Down).".into());
            remediation.push("Only read-only mounting is safe until hibernation is cleared.".into());
            PreflightStatus::FastStartupHibernated
        } else if mount_flag == MountFlag::ReadWrite {
            remediation.push(format!(
                "Partition {} is currently mounted read-write. Remount read-only before migrating to protect NTFS metadata.",
                p.path
            ));
            PreflightStatus::MountedReadWriteWarning
        } else {
            if mount_flag == MountFlag::Unmounted {
                remediation.push(format!(
                    "Mount read-only before scanning profiles: udisksctl mount -b {} --options ro",
                    p.path
                ));
            }
            PreflightStatus::ReadyReadOnly
        };

        checks.push(WindowsPartitionCheck {
            device: p.path.clone(),
            label: p.label.clone(),
            uuid: p.uuid.clone(),
            size_bytes: p.size_bytes,
            fstype: fs_raw,
            mountpoint: p.mountpoint.clone(),
            mount_flag,
            bitlocker_detected,
            has_hiberfil: probe.has_hiberfil,
            has_windows_dir: probe.has_windows_dir,
            has_users_dir: probe.has_users_dir,
            status,
            remediation_steps: remediation,
        });
    }

    let overall_status = if checks.is_empty() {
        PreflightStatus::NoWindowsPartitionFound
    } else if checks.iter().any(|c| c.status == PreflightStatus::BitLockerLocked) {
        PreflightStatus::BitLockerLocked
    } else if checks
        .iter()
        .any(|c| c.status == PreflightStatus::FastStartupHibernated)
    {
        PreflightStatus::FastStartupHibernated
    } else if checks
        .iter()
        .any(|c| c.status == PreflightStatus::MountedReadWriteWarning)
    {
        PreflightStatus::MountedReadWriteWarning
    } else {
        PreflightStatus::ReadyReadOnly
    };

    let notes = if checks.is_empty() {
        vec!["No NTFS or BitLocker Windows partition was detected on this machine.".into()]
    } else {
        vec!["Ultima OS never resizes, formats, or writes to Windows partitions.".into()]
    };

    PreflightReport {
        overall_status,
        windows_partitions: checks,
        notes,
    }
}

fn read_boot_sector_best_effort(device_path: &str) -> BootSectorKind {
    let Ok(mut f) = fs::File::open(device_path) else {
        return BootSectorKind::Unknown;
    };
    let mut buf = [0u8; 512];
    if f.read_exact(&mut buf).is_ok() {
        detect_boot_sector_kind(&buf)
    } else {
        BootSectorKind::Unknown
    }
}

/// Runs a live non-destructive pre-flight check using `lsblk` and `/proc/mounts`.
pub fn run_live_preflight() -> PreflightReport {
    let lsblk_out = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,FSTYPE,LABEL,UUID,PARTTYPE,SIZE,MOUNTPOINT,MODEL",
        ])
        .output();

    let partitions = match lsblk_out {
        Ok(o) if o.status.success() => {
            parse_lsblk_json(&String::from_utf8_lossy(&o.stdout)).unwrap_or_default()
        }
        _ => {
            return PreflightReport {
                overall_status: PreflightStatus::NoWindowsPartitionFound,
                windows_partitions: Vec::new(),
                notes: vec!["`lsblk` unavailable in this environment; no partitions scanned.".into()],
            };
        }
    };

    let proc_mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    evaluate_preflight(
        &partitions,
        &proc_mounts,
        inspect_mounted_windows_root,
        read_boot_sector_best_effort,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_bitlocker_and_ntfs_boot_sectors() {
        let mut bitlocker = [0u8; 512];
        bitlocker[3..11].copy_from_slice(b"-FVE-FS-");
        assert_eq!(detect_boot_sector_kind(&bitlocker), BootSectorKind::BitLockerFve);

        let mut ntfs = [0u8; 512];
        ntfs[3..11].copy_from_slice(b"NTFS    ");
        assert_eq!(detect_boot_sector_kind(&ntfs), BootSectorKind::Ntfs);

        assert_eq!(detect_boot_sector_kind(&[0u8; 16]), BootSectorKind::Unknown);
    }

    #[test]
    fn parses_lsblk_json_and_classifies_preflight_states() {
        let sample = r#"{
            "blockdevices": [{
                "name": "nvme0n1",
                "path": "/dev/nvme0n1",
                "size": 512110190592,
                "children": [
                    {
                        "name": "nvme0n1p3",
                        "path": "/dev/nvme0n1p3",
                        "fstype": "ntfs",
                        "label": "Windows",
                        "uuid": "ABCD-1234",
                        "parttype": "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
                        "size": 250000000000,
                        "mountpoint": "/run/media/user/Windows"
                    },
                    {
                        "name": "nvme0n1p4",
                        "path": "/dev/nvme0n1p4",
                        "fstype": "BitLocker",
                        "label": "BitLockerData",
                        "size": 100000000000,
                        "mountpoint": null
                    }
                ]
            }]
        }"#;
        let parts = parse_lsblk_json(sample).unwrap();
        assert_eq!(parts.len(), 3);

        let mounts = "/dev/nvme0n1p3 /run/media/user/Windows ntfs3 ro,relatime 0 0\n";
        let report = evaluate_preflight(
            &parts,
            mounts,
            |_| MountedRootProbe {
                has_hiberfil: true,
                has_windows_dir: true,
                has_users_dir: true,
            },
            |_| BootSectorKind::Unknown,
        );
        assert_eq!(report.windows_partitions.len(), 2);
        assert_eq!(report.overall_status, PreflightStatus::BitLockerLocked);
        assert_eq!(
            report.windows_partitions[0].status,
            PreflightStatus::FastStartupHibernated
        );
        assert_eq!(report.windows_partitions[0].mount_flag, MountFlag::ReadOnly);
        assert_eq!(
            report.windows_partitions[1].status,
            PreflightStatus::BitLockerLocked
        );
        assert!(!report.windows_partitions[1].remediation_steps.is_empty());
    }

    #[test]
    fn flags_read_write_ntfs_mount_as_warning() {
        let parts = vec![PartitionInfo {
            name: "sda2".into(),
            path: "/dev/sda2".into(),
            fstype: Some("ntfs".into()),
            label: Some("Windows".into()),
            uuid: None,
            parttype: None,
            size_bytes: 100,
            mountpoint: Some("/mnt/win".into()),
            model: None,
        }];
        let mounts = "/dev/sda2 /mnt/win ntfs3 rw,relatime 0 0\n";
        let report = evaluate_preflight(
            &parts,
            mounts,
            |_| MountedRootProbe {
                has_hiberfil: false,
                has_windows_dir: true,
                has_users_dir: true,
            },
            |_| BootSectorKind::Ntfs,
        );
        assert_eq!(report.overall_status, PreflightStatus::MountedReadWriteWarning);
    }
}
