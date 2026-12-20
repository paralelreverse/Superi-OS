//! Tier A Hardware Settings Extensions:
//! - Printers & Scanners (CUPS IPP Everywhere + `ipp-usb` + `sane-airscan`)
//! - QMK / VIA Keyboards (`ultima-hid-helper` 0xFF60 interface 01)
//! - Bluetooth Audio & Earbuds (WirePlumber LDAC/AAC/SBC-XQ codec config + ANC modes)
//! - VR & Peripherals (OpenXR `active_runtime.json`, Steam Flatpak override, `libratbag`, `Solaar`, `OpenRGB`)

use crate::state::{config_root, home_root};
use std::fs;
use std::path::Path;
use std::process::Command;
use ultima_settings_ext_protocol::{
    DeclarativeWidget, ExtensionMetadata, ExtensionPageSchema, ExtensionSection,
};

pub fn printers_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "printers".into(),
            title: "Printers & Scanners".into(),
            icon_name: "printer-symbolic".into(),
            subtitle: "CUPS IPP Everywhere · ipp-usb · sane-airscan".into(),
        },
        sections: vec![ExtensionSection {
            title: "Driverless Discovery".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "ipp_usb_enabled".into(),
                    label: "USB Driverless Printing (ipp-usb)".into(),
                    description: Some("Automatically exposes modern USB printers via IPP Everywhere.".into()),
                    value: true,
                },
                DeclarativeWidget::Toggle {
                    id: "sane_airscan_enabled".into(),
                    label: "Network & eSCL Scanners (sane-airscan)".into(),
                    description: None,
                    value: true,
                },
                DeclarativeWidget::ActionButton {
                    id: "cups_discover".into(),
                    label: "Scan for Printers & Scanners".into(),
                },
            ],
        }],
    }
}

pub fn qmk_via_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "qmk-via".into(),
            title: "QMK / VIA Keyboards".into(),
            icon_name: "input-keyboard-symbolic".into(),
            subtitle: "via-protocol via Polkit HID helper (0xFF60 interface 01)".into(),
        },
        sections: vec![ExtensionSection {
            title: "Keymap & Layers".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: "Strict VIA Isolation Active".into(),
                    detail: "Access scoped strictly to VIA raw HID interface 01 (usage page 0xFF60).".into(),
                },
                DeclarativeWidget::KeymapPreview {
                    id: "layer_0".into(),
                    layer: 0,
                    summary: "Base Layer (QWERTY) · Ready for VIA sync".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "via_probe".into(),
                    label: "Detect VIA Keyboard".into(),
                },
            ],
        }],
    }
}

pub fn bluetooth_audio_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "bt-audio".into(),
            title: "Bluetooth Audio & Earbuds".into(),
            icon_name: "audio-headphones-symbolic".into(),
            subtitle: "Galaxy Buds · AirPods (librepods-rs) · Sony XM5+ · PipeWire LDAC".into(),
        },
        sections: vec![ExtensionSection {
            title: "Noise Control & Codecs".into(),
            widgets: vec![
                DeclarativeWidget::Dropdown {
                    id: "anc_mode".into(),
                    label: "Active Noise Control".into(),
                    options: vec!["ANC".into(), "Transparency".into(), "Ambient".into(), "Off".into()],
                    selected: "ANC".into(),
                },
                DeclarativeWidget::Dropdown {
                    id: "pipewire_codec".into(),
                    label: "Preferred PipeWire Bluetooth Codec".into(),
                    options: vec!["LDAC (High Quality)".into(), "AAC".into(), "SBC-XQ".into()],
                    selected: "LDAC (High Quality)".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "bt_devices_refresh".into(),
                    label: "List Connected Earbuds".into(),
                },
            ],
        }],
    }
}

pub fn vr_peripherals_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "vr-peripherals".into(),
            title: "VR & Peripherals".into(),
            icon_name: "input-gaming-symbolic".into(),
            subtitle: "Envision · Monado/WiVRn · ALVR · libratbag · Solaar · OpenRGB".into(),
        },
        sections: vec![
            ExtensionSection {
                title: "OpenXR & Steam Flatpak Bridge".into(),
                widgets: vec![
                    DeclarativeWidget::Dropdown {
                        id: "openxr_runtime".into(),
                        label: "Active OpenXR Runtime".into(),
                        options: vec!["WiVRn (Envision)".into(), "Monado".into(), "ALVR".into()],
                        selected: "WiVRn (Envision)".into(),
                    },
                    DeclarativeWidget::ActionButton {
                        id: "apply_steam_openxr_override".into(),
                        label: "Apply Steam Flatpak OpenXR Override".into(),
                    },
                ],
            },
            ExtensionSection {
                title: "Mice, Receivers & Lighting".into(),
                widgets: vec![
                    DeclarativeWidget::Toggle {
                        id: "libratbag_enabled".into(),
                        label: "Gaming Mouse DPI & Profiles (libratbag)".into(),
                        description: None,
                        value: true,
                    },
                    DeclarativeWidget::Toggle {
                        id: "solaar_enabled".into(),
                        label: "Logitech Bolt / Unifying (Solaar)".into(),
                        description: None,
                        value: true,
                    },
                    DeclarativeWidget::Toggle {
                        id: "openrgb_enabled".into(),
                        label: "Peripheral Lighting (OpenRGB)".into(),
                        description: None,
                        value: false,
                    },
                    DeclarativeWidget::ActionButton {
                        id: "probe_peripherals".into(),
                        label: "Probe Mice & Receivers".into(),
                    },
                ],
            },
        ],
    }
}

/// Render WirePlumber Bluetooth codec drop-in (`50-ultima-bt-codec.conf`).
pub fn render_wireplumber_bt_codec_conf(selection: &str) -> String {
    let codec_list = if selection.starts_with("LDAC") {
        "[ ldac aac sbc_xq sbc ]"
    } else if selection.eq_ignore_ascii_case("AAC") {
        "[ aac sbc_xq sbc ]"
    } else {
        "[ sbc_xq sbc ]"
    };
    format!(
        "monitor.bluez.properties = {{\n  bluez5.enable-sbc-xq = true\n  bluez5.codecs = {codec_list}\n}}\n"
    )
}

/// Render OpenXR `active_runtime.json` pointing to the selected Linux runtime manifest.
pub fn render_openxr_active_runtime_json(selection: &str) -> String {
    let lib_path = if selection.starts_with("WiVRn") {
        "/usr/share/openxr/1/openxr_wivrn.json"
    } else if selection == "ALVR" {
        "/usr/share/openxr/1/openxr_alvr.json"
    } else {
        "/usr/share/openxr/1/openxr_monado.json"
    };
    serde_json::json!({
        "file_format_version": "1.0.0",
        "runtime": {
            "name": selection,
            "library_path": lib_path,
        }
    })
    .to_string()
}

pub fn write_wireplumber_bt_codec(selection: &str) -> std::io::Result<()> {
    let dir = config_root().join("wireplumber/wireplumber.conf.d");
    fs::create_dir_all(&dir)?;
    let path = dir.join("50-ultima-bt-codec.conf");
    fs::write(path, render_wireplumber_bt_codec_conf(selection))
}

pub fn write_openxr_runtime(selection: &str) -> std::io::Result<()> {
    let dir = config_root().join("openxr/1");
    fs::create_dir_all(&dir)?;
    let path = dir.join("active_runtime.json");
    fs::write(path, render_openxr_active_runtime_json(selection))
}

pub fn handle_hardware_widget(ext_id: &str, widget_id: &str, val: &str) {
    match (ext_id, widget_id) {
        ("bt-audio", "pipewire_codec") => {
            let _ = write_wireplumber_bt_codec(val);
        }
        ("vr-peripherals", "openxr_runtime") => {
            let _ = write_openxr_runtime(val);
        }
        _ => {
            let _ = home_root();
        }
    }
}

pub fn handle_hardware_action(action_id: &str) -> Option<String> {
    let out = match action_id {
        "cups_discover" => {
            let printers = Command::new("lpstat")
                .args(["-p", "-d"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "No printers reported by CUPS".into());
            let scanners = Command::new("scanimage")
                .arg("-L")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "No scanners detected".into());
            format!("{printers}\n\nScanners:\n{scanners}")
        }
        "apply_steam_openxr_override" => {
            let ok = Command::new("flatpak")
                .args([
                    "override",
                    "--user",
                    "--filesystem=xdg-config/openxr:ro",
                    "com.valvesoftware.Steam",
                ])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                "Steam OpenXR override applied".into()
            } else {
                "Failed to apply Steam override".into()
            }
        }
        "via_probe" => Command::new("busctl")
            .args([
                "call",
                "org.ultima.HidHelper",
                "/org/ultima/HidHelper",
                "org.ultima.HidHelper",
                "ListViaHidrawDevices",
            ])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "VIA helper offline".into()),
        "bt_devices_refresh" => Command::new("bluetoothctl")
            .args(["devices", "Connected"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "No Bluetooth audio devices connected".into()),
        "probe_peripherals" => {
            let mice = Command::new("ratbagctl")
                .arg("list")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "No libratbag gaming mice found".into());
            let solaar = if Path::new("/usr/bin/solaar").exists() {
                "Solaar installed"
            } else {
                "Solaar not installed"
            };
            format!("{mice}\n{solaar}")
        }
        _ => return None,
    };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_wireplumber_bt_codec_and_openxr_manifests() {
        let ldac = render_wireplumber_bt_codec_conf("LDAC (High Quality)");
        assert!(ldac.contains("bluez5.codecs = [ ldac aac sbc_xq sbc ]"));
        let aac = render_wireplumber_bt_codec_conf("AAC");
        assert!(aac.contains("[ aac sbc_xq sbc ]"));

        let wivrn = render_openxr_active_runtime_json("WiVRn (Envision)");
        assert!(wivrn.contains("openxr_wivrn.json"));
        let monado = render_openxr_active_runtime_json("Monado");
        assert!(monado.contains("openxr_monado.json"));
    }
}
