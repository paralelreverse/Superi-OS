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

/// The image reference the system is booted from, read from `bootc status --json`.
pub fn parse_booted_image(bootc_status_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(bootc_status_json).ok()?;
    v.pointer("/status/booted/image/image/image")
        .and_then(|s| s.as_str())
        .map(str::to_owned)
}

/// Same registry/owner, NVIDIA flavor. `None` if already NVIDIA or not an Ultima image.
pub fn nvidia_image_ref(booted: &str) -> Option<String> {
    if booted.contains("ultima-atomic-nvidia") {
        return None;
    }
    booted
        .contains("ultima-atomic-main")
        .then(|| booted.replace("ultima-atomic-main", "ultima-atomic-nvidia"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverAdvice {
    /// Open drivers already cover this hardware.
    AllGood,
    /// NVIDIA card on the open-Mesa image: offer to switch flavors.
    SwitchToNvidia { target_image: String },
    /// NVIDIA card, already on the NVIDIA image.
    NvidiaReady,
    /// NVIDIA card but we cannot tell which image is running.
    NvidiaUnknownImage,
}

pub fn driver_advice(gpus: &[GpuVendor], booted_image: Option<&str>) -> DriverAdvice {
    if !gpus.contains(&GpuVendor::Nvidia) {
        return DriverAdvice::AllGood;
    }
    match booted_image {
        Some(img) if img.contains("ultima-atomic-nvidia") => DriverAdvice::NvidiaReady,
        Some(img) => match nvidia_image_ref(img) {
            Some(target_image) => DriverAdvice::SwitchToNvidia { target_image },
            None => DriverAdvice::NvidiaUnknownImage,
        },
        None => DriverAdvice::NvidiaUnknownImage,
    }
}

pub fn driver_advice_text(advice: &DriverAdvice) -> String {
    match advice {
        DriverAdvice::AllGood => "Your graphics are fully supported by the built-in open drivers. Nothing to install.".into(),
        DriverAdvice::NvidiaReady => "NVIDIA drivers are already installed and signed for Secure Boot.".into(),
        DriverAdvice::SwitchToNvidia { .. } => "You have an NVIDIA graphics card. Install the NVIDIA edition for full speed and battery life. It downloads in the background and is used after the next restart; you can switch back any time.".into(),
        DriverAdvice::NvidiaUnknownImage => "You have an NVIDIA graphics card, but we could not check which edition is installed. You can switch editions later in Settings → System & Updates.".into(),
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
    fn nvidia_advice_switches_same_registry() {
        let json = r#"{"status":{"booted":{"image":{"image":{"image":"ghcr.io/acme/ultima-atomic-main:latest","transport":"registry"}}}}}"#;
        let booted = parse_booted_image(json).unwrap();
        assert_eq!(
            driver_advice(&[GpuVendor::Intel, GpuVendor::Nvidia], Some(booted.as_str())),
            DriverAdvice::SwitchToNvidia { target_image: "ghcr.io/acme/ultima-atomic-nvidia:latest".into() }
        );
        assert_eq!(driver_advice(&[GpuVendor::Amd], Some(booted.as_str())), DriverAdvice::AllGood);
        assert_eq!(
            driver_advice(&[GpuVendor::Nvidia], Some("ghcr.io/acme/ultima-atomic-nvidia:latest")),
            DriverAdvice::NvidiaReady
        );
        assert_eq!(driver_advice(&[GpuVendor::Nvidia], None), DriverAdvice::NvidiaUnknownImage);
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
