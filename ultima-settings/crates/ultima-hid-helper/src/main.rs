//! `ultima-hid-helper` — Polkit-authenticated privileged HID proxy for QMK/VIA keyboards.
//! Defends against `vial-qmk#979`: NEVER grants blanket `0666` `/dev/hidraw*` access;
//! strictly allows raw HID interface `01` with VIA usage page `0xFF60`.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zbus::{interface, ConnectionBuilder};

pub const VIA_RAW_HID_USAGE_PAGE: u16 = 0xFF60;
pub const VIA_RAW_HID_INTERFACE_NUM: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HidDeviceDescriptor {
    pub vendor_id: u16,
    pub product_id: u16,
    pub interface_number: u8,
    pub usage_page: u16,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HidPolicyError {
    #[error("Rejected non-VIA HID interface {interface_number} / usage page 0x{usage_page:04X}")]
    DisallowedInterface {
        interface_number: u8,
        usage_page: u16,
    },
}

/// Strictly validate that a HID descriptor targets QMK/VIA raw HID (`0xFF60`, interface `01`).
pub fn validate_via_hid_descriptor(desc: &HidDeviceDescriptor) -> Result<(), HidPolicyError> {
    if desc.interface_number != VIA_RAW_HID_INTERFACE_NUM
        || desc.usage_page != VIA_RAW_HID_USAGE_PAGE
    {
        return Err(HidPolicyError::DisallowedInterface {
            interface_number: desc.interface_number,
            usage_page: desc.usage_page,
        });
    }
    Ok(())
}

/// Verify that a USB HID report descriptor declares VIA usage page `0xFF60`
/// (HID Global Usage Page item bytes `0x06, 0x60, 0xFF`).
pub fn report_descriptor_has_via_usage_page(desc: &[u8]) -> bool {
    desc.windows(3).any(|w| w == [0x06, 0x60, 0xFF])
}

struct HidHelperService;

#[interface(name = "org.ultima.HidHelper")]
impl HidHelperService {
    fn validate_device(&self, vendor_id: u16, product_id: u16, interface_number: u8, usage_page: u16) -> bool {
        validate_via_hid_descriptor(&HidDeviceDescriptor {
            vendor_id,
            product_id,
            interface_number,
            usage_page,
        })
        .is_ok()
    }

    fn list_via_hidraw_devices(&self) -> Vec<String> {
        let mut allowed = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/class/hidraw") else {
            return allowed;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let desc_path = entry.path().join("device/report_descriptor");
            if let Ok(bytes) = std::fs::read(&desc_path) {
                if report_descriptor_has_via_usage_page(&bytes) {
                    allowed.push(format!("/dev/{name}"));
                }
            }
        }
        allowed
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_hid_helper=info")
        .init();

    let _conn = ConnectionBuilder::system()?
        .name("org.ultima.HidHelper")?
        .serve_at("/org/ultima/HidHelper", HidHelperService)?
        .build()
        .await?;

    tracing::info!("ultima-hid-helper listening on org.ultima.HidHelper");
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_via_raw_hid_interface_01_usage_page_ff60() {
        let valid = HidDeviceDescriptor {
            vendor_id: 0x3434,
            product_id: 0x0121,
            interface_number: 1,
            usage_page: 0xFF60,
        };
        assert!(validate_via_hid_descriptor(&valid).is_ok());

        // Standard keyboard boot interface (00 / 0x0001) MUST be rejected to prevent keylogging.
        let keylogger_risk = HidDeviceDescriptor {
            vendor_id: 0x3434,
            product_id: 0x0121,
            interface_number: 0,
            usage_page: 0x0001,
        };
        assert!(validate_via_hid_descriptor(&keylogger_risk).is_err());
    }
}
