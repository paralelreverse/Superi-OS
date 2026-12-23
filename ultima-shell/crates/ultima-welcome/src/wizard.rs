//! Pure, testable logic behind Ultima Welcome: step order, hardware detection,
//! panel layout files, and plain-language status text. No UI code lives here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_shell_common::user_settings::DesktopLayout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeStep {
    DesktopLayout,
    DriversHardware,
    CloudAccounts,
    SafetyNets,
}

impl WelcomeStep {
    pub const ALL: [WelcomeStep; 4] = [
        WelcomeStep::DesktopLayout,
        WelcomeStep::DriversHardware,
        WelcomeStep::CloudAccounts,
        WelcomeStep::SafetyNets,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            WelcomeStep::DesktopLayout => "Desktop Layout",
            WelcomeStep::DriversHardware => "Drivers & Hardware",
            WelcomeStep::CloudAccounts => "Cloud Accounts",
            WelcomeStep::SafetyNets => "Automatic Safety Nets",
        }
    }

    /// Page heading shown above the step content (matches the Welcome mockup).
    pub fn heading(self) -> &'static str {
        match self {
            WelcomeStep::DesktopLayout => "Choose Your Desktop Experience",
            WelcomeStep::DriversHardware => "Drivers & Hardware",
            WelcomeStep::CloudAccounts => "Connect Your Cloud Accounts",
            WelcomeStep::SafetyNets => "Automatic Safety Nets",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            WelcomeStep::DesktopLayout => "You can change this anytime in Unified Settings with one click.",
            WelcomeStep::DriversHardware => "We checked your graphics hardware. Nothing here needs a terminal.",
            WelcomeStep::CloudAccounts => "Choose the cloud storage you use. Your files sync to a normal folder on this PC.",
            WelcomeStep::SafetyNets => "Updates install in the background and can always be undone.",
        }
    }

    /// Label for the footer's next button, e.g. "Next: Hardware & Drivers".
    pub fn next_button_label(self) -> String {
        match self.next() {
            Some(WelcomeStep::DriversHardware) => "Next: Hardware & Drivers →".into(),
            Some(next) => format!("Next: {} →", next.title()),
            None => "Start using Ultima OS".into(),
        }
    }

    pub fn next(self) -> Option<WelcomeStep> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn prev(self) -> Option<WelcomeStep> {
        self.index().checked_sub(1).map(|i| Self::ALL[i])
    }
}

pub fn layout_label(layout: DesktopLayout) -> &'static str {
    match layout {
        DesktopLayout::Ultima => "Ultima OS (Default)",
        DesktopLayout::ClearWall => "Clear Wall (Windows-like)",
        DesktopLayout::FruitLike => "FruitOS-like",
    }
}

/// Short name used on the card's select button ("Select Ultima").
pub fn layout_short_name(layout: DesktopLayout) -> &'static str {
    match layout {
        DesktopLayout::Ultima => "Ultima",
        DesktopLayout::ClearWall => "Clear Wall",
        DesktopLayout::FruitLike => "FruitOS",
    }
}

pub fn layout_description(layout: DesktopLayout) -> &'static str {
    match layout {
        DesktopLayout::Ultima => "Sleek, ergonomic 48px taskbar with dedicated Hub notifications, Control Dashboard, and semantic AI search.",
        DesktopLayout::ClearWall => "Familiar Windows-like taskbar and launcher. Clean, straightforward apps-only launcher with Power in footer.",
        DesktopLayout::FruitLike => "Familiar top menu bar and bottom application dock with floating rounded glass containers.",
    }
}

// ---------------------------------------------------------------------------
// Hardware
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl GpuVendor {
    pub fn from_pci_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "0x10de" => GpuVendor::Nvidia,
            "0x1002" => GpuVendor::Amd,
            "0x8086" => GpuVendor::Intel,
            _ => GpuVendor::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Amd => "AMD",
            GpuVendor::Intel => "Intel",
            GpuVendor::Other => "Other",
        }
    }
}

/// Reads `<drm_root>/cardN/device/vendor` for every GPU (connectors like
/// `card0-HDMI-A-1` are skipped). Duplicates are removed.
pub fn detect_gpus(drm_root: &Path) -> Vec<GpuVendor> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(drm_root) else {
        return found;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit()) && n.len() > 4)
        .collect();
    names.sort();
    for name in names {
        if let Ok(id) = fs::read_to_string(drm_root.join(&name).join("device/vendor")) {
            let v = GpuVendor::from_pci_id(&id);
            if !found.contains(&v) {
                found.push(v);
            }
        }
    }
    found
}

/// Exists only while NVIDIA's own kernel module is loaded.
pub const NVIDIA_PROC: &str = "/proc/driver/nvidia/version";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverAdvice {
    /// Open drivers already cover this hardware.
    AllGood,
    /// NVIDIA card running on NVIDIA's driver.
    NvidiaReady,
    /// NVIDIA card running on the basic driver: an older card, or Secure Boot
    /// refused the NVIDIA module.
    NvidiaBasic { secure_boot: bool },
}

/// Every Ultima image carries the AMD, Intel and NVIDIA drivers, so there is
/// nothing to download: this only reports which driver took the card.
pub fn driver_advice(gpus: &[GpuVendor], nvidia_loaded: bool, secure_boot: bool) -> DriverAdvice {
    if !gpus.contains(&GpuVendor::Nvidia) {
        DriverAdvice::AllGood
    } else if nvidia_loaded {
        DriverAdvice::NvidiaReady
    } else {
        DriverAdvice::NvidiaBasic { secure_boot }
    }
}

/// Reads the UEFI `SecureBoot` variable: 4 attribute bytes, then 1 when on.
pub fn secure_boot_enabled(efivars: &Path) -> bool {
    fs::read(efivars.join("SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c"))
        .is_ok_and(|v| v.get(4) == Some(&1))
}

pub fn driver_advice_text(advice: &DriverAdvice) -> &'static str {
    match advice {
        DriverAdvice::AllGood => "Your graphics are fully supported by the built-in open drivers. Nothing to install.",
        DriverAdvice::NvidiaReady => "Your NVIDIA card is using the built-in NVIDIA driver. Nothing to install.",
        DriverAdvice::NvidiaBasic { secure_boot: true } => "Your NVIDIA card is using the basic driver because Secure Boot blocks the NVIDIA one. For full speed, turn off Secure Boot in your PC's firmware settings and restart.",
        DriverAdvice::NvidiaBasic { secure_boot: false } => "Your NVIDIA card is using the basic driver. This is normal for cards older than the GTX 16 and RTX 20 series.",
    }
}

// ---------------------------------------------------------------------------
// Desktop layout → COSMIC panel config (per-user overrides)
// ---------------------------------------------------------------------------

/// Per-user COSMIC config keys Welcome manages. The system defaults in
/// /usr/share/cosmic are never touched; removing these files reverts to them.
pub const MANAGED_PANEL_KEYS: &[&str] = &[
    "com.system76.CosmicPanel/v1/entries",
    "com.system76.CosmicPanel.Panel/v1/anchor",
    "com.system76.CosmicPanel.Dock/v1/name",
    "com.system76.CosmicPanel.Dock/v1/anchor",
    "com.system76.CosmicPanel.Dock/v1/expand_to_edges",
    "com.system76.CosmicPanel.Dock/v1/plugins_center",
    "com.system76.CosmicPanel.Dock/v1/plugins_wings",
];

/// Files to write (relative key path, RON value) for a layout.
pub fn panel_overrides(layout: DesktopLayout) -> Vec<(&'static str, &'static str)> {
    match layout {
        DesktopLayout::Ultima | DesktopLayout::ClearWall => Vec::new(),
        DesktopLayout::FruitLike => vec![
            ("com.system76.CosmicPanel/v1/entries", "[\n    \"Panel\",\n    \"Dock\",\n]\n"),
            ("com.system76.CosmicPanel.Panel/v1/anchor", "Top\n"),
            ("com.system76.CosmicPanel.Dock/v1/name", "\"Dock\"\n"),
            ("com.system76.CosmicPanel.Dock/v1/anchor", "Bottom\n"),
            ("com.system76.CosmicPanel.Dock/v1/expand_to_edges", "false\n"),
            (
                "com.system76.CosmicPanel.Dock/v1/plugins_center",
                "Some([\n    \"com.system76.CosmicAppList\",\n])\n",
            ),
            ("com.system76.CosmicPanel.Dock/v1/plugins_wings", "None\n"),
        ],
    }
}

/// `~/.config/cosmic`
pub fn cosmic_user_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("cosmic")
}

pub fn apply_panel_layout(layout: DesktopLayout, cosmic_dir: &Path) -> io::Result<()> {
    for key in MANAGED_PANEL_KEYS {
        let p = cosmic_dir.join(key);
        if p.exists() {
            fs::remove_file(&p)?;
        }
    }
    for (key, value) in panel_overrides(layout) {
        let p = cosmic_dir.join(key);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, value)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Cloud accounts
// ---------------------------------------------------------------------------

pub const CLOUD_PROVIDERS: &[(&str, &str)] = &[
    ("google-drive", "Google Drive"),
    ("onedrive", "Microsoft OneDrive"),
    ("dropbox", "Dropbox"),
    ("nextcloud", "Nextcloud"),
];

pub fn toggle_provider(selected: &mut Vec<String>, id: &str) {
    if let Some(pos) = selected.iter().position(|p| p == id) {
        selected.remove(pos);
    } else {
        selected.push(id.to_string());
    }
}

// ---------------------------------------------------------------------------
// Safety nets
// ---------------------------------------------------------------------------

pub const AUTO_UPDATE_TIMER: &str = "bootc-fetch-apply-updates.timer";
pub const HIBERNATE_STATUS_FILE: &str = "/var/lib/ultima/hibernate-status";

/// Second line of the status file written by ultima-hibernate-setup.
pub fn hibernate_status_text(raw: Option<&str>) -> String {
    match raw.and_then(|r| r.lines().nth(1)) {
        Some(line) if !line.trim().is_empty() => line.trim().to_string(),
        _ => "Hibernation is still being set up; this finishes after the first restart.".into(),
    }
}

// ---------------------------------------------------------------------------
// First run
// ---------------------------------------------------------------------------

pub fn done_marker_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/welcome-done")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ultima_welcome_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn steps_walk_forward_and_back() {
        assert_eq!(WelcomeStep::DesktopLayout.prev(), None);
        assert_eq!(WelcomeStep::DesktopLayout.next(), Some(WelcomeStep::DriversHardware));
        assert_eq!(WelcomeStep::SafetyNets.next(), None);
        assert_eq!(WelcomeStep::SafetyNets.prev(), Some(WelcomeStep::CloudAccounts));
        assert_eq!(WelcomeStep::ALL.len(), 4);
        assert_eq!(WelcomeStep::DesktopLayout.next_button_label(), "Next: Hardware & Drivers →");
        assert_eq!(WelcomeStep::DriversHardware.next_button_label(), "Next: Cloud Accounts →");
        assert_eq!(WelcomeStep::SafetyNets.next_button_label(), "Start using Ultima OS");
    }

    #[test]
    fn detects_gpus_and_skips_connectors() {
        let d = tmpdir("drm");
        for (card, vendor) in [("card0", "0x8086\n"), ("card1", "0x10de\n")] {
            fs::create_dir_all(d.join(card).join("device")).unwrap();
            fs::write(d.join(card).join("device/vendor"), vendor).unwrap();
        }
        fs::create_dir_all(d.join("card0-eDP-1/device")).unwrap();
        fs::write(d.join("card0-eDP-1/device/vendor"), "0x1002").unwrap();
        assert_eq!(detect_gpus(&d), vec![GpuVendor::Intel, GpuVendor::Nvidia]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn nvidia_advice_follows_the_loaded_driver() {
        let hybrid = [GpuVendor::Intel, GpuVendor::Nvidia];
        assert_eq!(driver_advice(&hybrid, true, false), DriverAdvice::NvidiaReady);
        assert_eq!(driver_advice(&hybrid, false, true), DriverAdvice::NvidiaBasic { secure_boot: true });
        assert_eq!(driver_advice(&[GpuVendor::Amd], false, true), DriverAdvice::AllGood);
    }

    #[test]
    fn reads_the_secure_boot_variable() {
        let d = tmpdir("efivars");
        let var = d.join("SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c");
        assert!(!secure_boot_enabled(&d));
        fs::write(&var, [6, 0, 0, 0, 0]).unwrap();
        assert!(!secure_boot_enabled(&d));
        fs::write(&var, [6, 0, 0, 0, 1]).unwrap();
        assert!(secure_boot_enabled(&d));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn fruit_layout_writes_and_ultima_reverts() {
        let d = tmpdir("panel");
        apply_panel_layout(DesktopLayout::FruitLike, &d).unwrap();
        let anchor = fs::read_to_string(d.join("com.system76.CosmicPanel.Panel/v1/anchor")).unwrap();
        assert_eq!(anchor.trim(), "Top");
        assert!(fs::read_to_string(d.join("com.system76.CosmicPanel/v1/entries")).unwrap().contains("Dock"));

        apply_panel_layout(DesktopLayout::Ultima, &d).unwrap();
        for key in MANAGED_PANEL_KEYS {
            assert!(!d.join(key).exists(), "{key} should be removed");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn provider_toggle_and_hibernate_text() {
        let mut sel = Vec::new();
        toggle_provider(&mut sel, "onedrive");
        assert_eq!(sel, vec!["onedrive".to_string()]);
        toggle_provider(&mut sel, "onedrive");
        assert!(sel.is_empty());

        assert!(hibernate_status_text(Some("enabled\nSuspend-then-Hibernate is on.\n")).starts_with("Suspend-then"));
        assert!(hibernate_status_text(None).contains("first restart"));
    }
}
