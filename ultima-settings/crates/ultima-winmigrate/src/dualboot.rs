//! EFI BootNext one-shot switcher (`efibootmgr -v` / `--bootnext <id>`).
//! Never overwrites the permanent `BootOrder`, keeping Ultima OS as default.

use crate::WinMigrateError;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EfiBootEntry {
    pub id: String,
    pub active: bool,
    pub label: String,
    pub device_path: String,
    pub is_windows: bool,
    pub is_ultima_or_fedora: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EfiBootState {
    pub boot_current: Option<String>,
    pub boot_next: Option<String>,
    pub boot_order: Vec<String>,
    pub entries: Vec<EfiBootEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchPlan {
    pub target_entry_id: String,
    pub target_label: String,
    pub command: Vec<String>,
    pub one_shot: bool,
}

/// Parses `efibootmgr -v` output into structured boot entries.
pub fn parse_efibootmgr_output(raw: &str) -> EfiBootState {
    let mut state = EfiBootState::default();

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("BootCurrent:") {
            state.boot_current = Some(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("BootNext:") {
            state.boot_next = Some(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("BootOrder:") {
            state.boot_order = rest
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Boot") {
            if rest.len() < 5 {
                continue;
            }
            let id = &rest[..4];
            if !id.chars().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let after_id = &rest[4..];
            let (active, remainder) = if let Some(r) = after_id.strip_prefix('*') {
                (true, r.trim())
            } else {
                (false, after_id.trim())
            };
            let (label, device_path) = match remainder.split_once('\t') {
                Some((l, dp)) => (l.trim().to_string(), dp.trim().to_string()),
                None => (remainder.to_string(), String::new()),
            };
            let lower_label = label.to_ascii_lowercase();
            let lower_dp = device_path.to_ascii_lowercase();
            let is_windows = lower_label.contains("windows boot manager")
                || lower_dp.contains("bootmgfw.efi")
                || lower_dp.contains("\\efi\\microsoft\\");
            let is_ultima_or_fedora = lower_label.contains("ultima")
                || lower_label.contains("fedora")
                || lower_dp.contains("\\efi\\fedora\\");

            state.entries.push(EfiBootEntry {
                id: id.to_ascii_uppercase(),
                active,
                label,
                device_path,
                is_windows,
                is_ultima_or_fedora,
            });
        }
    }

    state
}

/// Builds a one-shot `efibootmgr --bootnext <XXXX>` plan targeting Windows Boot Manager.
pub fn plan_reboot_to_windows(state: &EfiBootState) -> Result<SwitchPlan, WinMigrateError> {
    let win = state
        .entries
        .iter()
        .find(|e| e.is_windows && e.active)
        .or_else(|| state.entries.iter().find(|e| e.is_windows))
        .ok_or(WinMigrateError::NoWindowsBootEntry)?;

    Ok(SwitchPlan {
        target_entry_id: win.id.clone(),
        target_label: win.label.clone(),
        command: vec![
            "efibootmgr".into(),
            "--bootnext".into(),
            win.id.clone(),
        ],
        one_shot: true,
    })
}

/// Safe read-only mount command for inspecting a Windows NTFS partition.
pub fn build_readonly_mount_command(device_path: &str) -> Vec<String> {
    vec![
        "udisksctl".into(),
        "mount".into(),
        "-b".into(),
        device_path.to_string(),
        "--options".into(),
        "ro".into(),
    ]
}

/// Queries live EFI boot entries via `efibootmgr -v`.
pub fn query_live_efi_state() -> Result<EfiBootState, WinMigrateError> {
    let out = Command::new("efibootmgr").arg("-v").output()?;
    Ok(parse_efibootmgr_output(&String::from_utf8_lossy(&out.stdout)))
}

/// Executes a one-shot Windows BootNext switch ONLY when `confirmed == true`.
/// Non-root callers go through the polkit-gated `org.ultima.BootNextHelper` system D-Bus service.
pub fn execute_reboot_to_windows(plan: &SwitchPlan, confirmed: bool) -> Result<String, WinMigrateError> {
    if !confirmed {
        return Err(WinMigrateError::ConfirmationRequired);
    }
    let is_root = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(2))
                .and_then(|u| u.parse::<u32>().ok())
        })
        == Some(0);

    if is_root {
        let out = Command::new(&plan.command[0])
            .args(&plan.command[1..])
            .output()?;
        if !out.status.success() {
            return Ok(format!(
                "Failed to schedule BootNext {}: {}",
                plan.target_entry_id,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        return Ok(format!(
            "Scheduled one-shot boot into {} (BootNext {}). Reboot when ready; Ultima OS remains default.",
            plan.target_label, plan.target_entry_id
        ));
    }

    let out = Command::new("busctl")
        .args([
            "call",
            "org.ultima.BootNextHelper",
            "/org/ultima/BootNextHelper",
            "org.ultima.BootNextHelper",
            "SetWindowsBootNext",
        ])
        .output()?;
    if !out.status.success() {
        return Ok(format!(
            "Failed to schedule BootNext via polkit helper: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if msg.is_empty() {
        format!(
            "Scheduled one-shot boot into {} (BootNext {}). Ultima OS remains default.",
            plan.target_label, plan.target_entry_id
        )
    } else {
        msg
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_efibootmgr_and_plans_one_shot_windows_boot() {
        let sample = "\
BootCurrent: 0002
BootOrder: 0002,0001
Boot0001* Windows Boot Manager\tHD(1,GPT,1111,0x800,0x32000)/File(\\EFI\\Microsoft\\Boot\\bootmgfw.efi)
Boot0002* Fedora\tHD(1,GPT,1111,0x800,0x32000)/File(\\EFI\\fedora\\shimx64.efi)
";
        let state = parse_efibootmgr_output(sample);
        assert_eq!(state.boot_current.as_deref(), Some("0002"));
        assert_eq!(state.boot_order, vec!["0002", "0001"]);
        assert_eq!(state.entries.len(), 2);
        assert!(state.entries[0].is_windows);
        assert!(state.entries[1].is_ultima_or_fedora);

        let plan = plan_reboot_to_windows(&state).unwrap();
        assert!(plan.one_shot);
        assert_eq!(plan.target_entry_id, "0001");
        assert_eq!(plan.command, vec!["efibootmgr", "--bootnext", "0001"]);
        assert!(execute_reboot_to_windows(&plan, false).is_err());
    }

    #[test]
    fn readonly_mount_command_always_passes_ro() {
        assert_eq!(
            build_readonly_mount_command("/dev/nvme0n1p3"),
            vec!["udisksctl", "mount", "-b", "/dev/nvme0n1p3", "--options", "ro"]
        );
    }
}
