//! Out-of-process Tier A Hardware Settings Extensions served over D-Bus
//! (`org.ultima.SettingsExtension`):
//! - Printers & Scanners (CUPS IPP Everywhere + `ipp-usb` + `sane-airscan`)
//! - QMK / VIA Keyboards (`via-protocol` + `ultima-hid-helper` 0xFF60 interface 01)
//! - Bluetooth Audio (`GalaxyBudsClient`, `librepods-rs`, Sony XM5+, PipeWire LDAC/EQ)
//! - VR & Peripherals (`Envision`/`Monado`/`WiVRn`/`xrizer`/`ALVR` OpenXR, `libratbag`, `Solaar`, `OpenRGB`)

use ultima_settings_ext_protocol::{
    DeclarativeWidget, ExtensionMetadata, ExtensionPageSchema, ExtensionSection,
};
use zbus::{interface, ConnectionBuilder};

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
                ],
            },
        ],
    }
}

struct TierAExtensionService {
    schema: ExtensionPageSchema,
}

#[interface(name = "org.ultima.SettingsExtension")]
impl TierAExtensionService {
    fn get_page_schema(&self) -> String {
        serde_json::to_string(&self.schema).unwrap_or_else(|_| "{}".into())
    }

    fn set_widget_value(&self, widget_id: &str, value_json: &str) -> bool {
        tracing::info!(ext = %self.schema.meta.id, %widget_id, %value_json, "Extension value updated");
        true
    }

    fn trigger_action(&self, action_id: &str) -> String {
        tracing::info!(ext = %self.schema.meta.id, %action_id, "Extension action triggered");
        match action_id {
            "cups_discover" => std::process::Command::new("lpstat")
                .args(["-p", "-d"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_else(|| "No printers reported by CUPS".into()),
            "apply_steam_openxr_override" => {
                let ok = std::process::Command::new("flatpak")
                    .args([
                        "override",
                        "--user",
                        "--filesystem=xdg-config/openxr:ro",
                        "com.valvesoftware.Steam",
                    ])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if ok { "Steam OpenXR override applied".into() } else { "Failed to apply Steam override".into() }
            }
            "via_probe" => std::process::Command::new("busctl")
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
                .unwrap_or_else(|| "VIA helper offline".into()),
            _ => format!("ok:{action_id}"),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_ext_tier_a=info")
        .init();

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.SettingsExtension.TierA")?
        .serve_at("/org/ultima/SettingsExtension/Printers", TierAExtensionService { schema: printers_schema() })?
        .serve_at("/org/ultima/SettingsExtension/QmkVia", TierAExtensionService { schema: qmk_via_schema() })?
        .serve_at("/org/ultima/SettingsExtension/BluetoothAudio", TierAExtensionService { schema: bluetooth_audio_schema() })?
        .serve_at("/org/ultima/SettingsExtension/VrPeripherals", TierAExtensionService { schema: vr_peripherals_schema() })?
        .build()
        .await?;

    tracing::info!("ultima-ext-tier-a serving 4 Tier A Settings Extensions over D-Bus");
    std::future::pending::<()>().await;
    Ok(())
}
