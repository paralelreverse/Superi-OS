//! `ultima-hid-helper` — polkit-gated privileged HID proxy for QMK/VIA keyboards.
//!
//! Defends against `vial-qmk#979`: the image ships NO udev rule that gives users raw
//! `/dev/hidraw*` access. This root system service (D-Bus activated) instead hands out a
//! file descriptor for a single raw HID node, and only when:
//! 1. polkit authorizes the calling process for `org.ultima.hid-helper.configure-via`, and
//! 2. sysfs shows the node is USB interface `01` whose report descriptor declares ONLY the
//!    VIA vendor usage page `0xFF60`, so it can never carry keystrokes or pointer data.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zbus::zvariant::{OwnedFd, Type, Value};
use zbus::{interface, ConnectionBuilder};

pub const VIA_RAW_HID_USAGE_PAGE: u16 = 0xFF60;
pub const VIA_RAW_HID_INTERFACE_NUM: u8 = 1;
pub const POLKIT_ACTION_CONFIGURE_VIA: &str = "org.ultima.hid-helper.configure-via";
/// polkit `CheckAuthorizationFlags::AllowUserInteraction`: let the session agent ask for a password.
const POLKIT_ALLOW_USER_INTERACTION: u32 = 0x1;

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
    #[error("`{0}` is not a /dev/hidrawN device path")]
    NotHidrawPath(String),
    #[error("{0}: report descriptor does not declare only the VIA usage page 0xFF60")]
    NotViaOnlyDescriptor(String),
    #[error("{0}: not USB HID interface 01")]
    WrongInterface(String),
    #[error("{0}: cannot read sysfs attributes ({1})")]
    Sysfs(String, String),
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

/// `/dev/hidraw3` → `hidraw3`. Any other path (other nodes, `..`, extra components) → `None`.
pub fn hidraw_name_from_dev_path(path: &str) -> Option<&str> {
    let name = path.strip_prefix("/dev/")?;
    let digits = name.strip_prefix("hidraw")?;
    if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(name)
}

/// Every usage page a HID report descriptor refers to: Global `Usage Page` items plus the
/// page half of 4-byte (extended) Local `Usage` / `Usage Minimum` / `Usage Maximum` items.
/// `None` if the descriptor is truncated.
pub fn report_descriptor_usage_pages(desc: &[u8]) -> Option<Vec<u32>> {
    let mut pages = Vec::new();
    let mut i = 0usize;
    while i < desc.len() {
        let prefix = desc[i];
        if prefix == 0xFE {
            // Long item: 0xFE, bDataSize, bLongItemTag, data[bDataSize].
            let size = usize::from(*desc.get(i + 1)?);
            let end = i + 3 + size;
            if end > desc.len() {
                return None;
            }
            i = end;
            continue;
        }
        let size = match prefix & 0x03 {
            3 => 4,
            n => usize::from(n),
        };
        let data = desc.get(i + 1..i + 1 + size)?;
        // Item data is little-endian.
        let value = data
            .iter()
            .rev()
            .fold(0u32, |acc, byte| (acc << 8) | u32::from(*byte));
        let item_type = (prefix >> 2) & 0x03;
        let tag = prefix >> 4;
        match (item_type, tag) {
            (1, 0) => pages.push(value),
            (2, 0..=2) if size == 4 => pages.push(value >> 16),
            _ => {}
        }
        i += 1 + size;
    }
    Some(pages)
}

/// True only for a pure VIA raw HID descriptor: it names at least one usage page and every
/// page it names is `0xFF60`. Keyboard, mouse and composite interfaces (pages 0x01, 0x07,
/// 0x0C…) are rejected, so access through this helper never exposes keystrokes.
pub fn report_descriptor_is_via_only(desc: &[u8]) -> bool {
    match report_descriptor_usage_pages(desc) {
        Some(pages) => {
            !pages.is_empty()
                && pages
                    .iter()
                    .all(|page| *page == u32::from(VIA_RAW_HID_USAGE_PAGE))
        }
        None => false,
    }
}

/// Parse sysfs `bInterfaceNumber` (two hex digits, e.g. `01\n`).
pub fn parse_interface_number(raw: &str) -> Option<u8> {
    u8::from_str_radix(raw.trim(), 16).ok()
}

/// Parse sysfs `dev` (`MAJOR:MINOR\n`).
pub fn parse_dev_numbers(raw: &str) -> Option<(u64, u64)> {
    let (major, minor) = raw.trim().split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Split a Linux `st_rdev` into (major, minor), same encoding as glibc `gnu_dev_major/minor`.
pub fn rdev_major_minor(rdev: u64) -> (u64, u64) {
    let major = ((rdev >> 32) & 0xffff_f000) | ((rdev >> 8) & 0x0000_0fff);
    let minor = ((rdev >> 12) & 0xffff_ff00) | (rdev & 0x0000_00ff);
    (major, minor)
}

/// Check in sysfs (rooted at `sysfs_root`, normally `/sys`) that `hidraw_name` is USB HID
/// interface 01 with a VIA-only report descriptor. Returns the node's (major, minor).
pub fn check_via_hidraw(sysfs_root: &Path, hidraw_name: &str) -> Result<(u64, u64), HidPolicyError> {
    let class_dir = sysfs_root.join("class/hidraw").join(hidraw_name);
    let sysfs_err =
        |e: std::io::Error| HidPolicyError::Sysfs(hidraw_name.to_string(), e.to_string());

    let descriptor = std::fs::read(class_dir.join("device/report_descriptor")).map_err(sysfs_err)?;
    if !report_descriptor_is_via_only(&descriptor) {
        return Err(HidPolicyError::NotViaOnlyDescriptor(hidraw_name.to_string()));
    }

    // `device` is the HID device; its parent is the USB interface that owns `bInterfaceNumber`.
    let hid_device = std::fs::canonicalize(class_dir.join("device")).map_err(sysfs_err)?;
    let interface = hid_device
        .parent()
        .and_then(|usb_interface| std::fs::read_to_string(usb_interface.join("bInterfaceNumber")).ok())
        .and_then(|raw| parse_interface_number(&raw));
    if interface != Some(VIA_RAW_HID_INTERFACE_NUM) {
        return Err(HidPolicyError::WrongInterface(hidraw_name.to_string()));
    }

    let dev = std::fs::read_to_string(class_dir.join("dev")).map_err(sysfs_err)?;
    parse_dev_numbers(&dev).ok_or_else(|| {
        HidPolicyError::Sysfs(hidraw_name.to_string(), format!("bad dev `{}`", dev.trim()))
    })
}

/// Open `/dev/<hidraw_name>` read-write and make sure the descriptor is the node sysfs vetted
/// (same character device major:minor), so a replug between check and open cannot swap devices.
fn open_checked_hidraw(hidraw_name: &str, expected: (u64, u64)) -> Result<std::fs::File, String> {
    let path = format!("/dev/{hidraw_name}");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{path}: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("{path}: {e}"))?;
    if !meta.file_type().is_char_device() || rdev_major_minor(meta.rdev()) != expected {
        return Err(format!("{path} changed while it was being checked"));
    }
    Ok(file)
}

#[derive(Debug, Serialize, Type)]
struct PolkitSubject<'a> {
    kind: &'a str,
    details: HashMap<&'a str, Value<'a>>,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize, Type)]
struct PolkitAuthorizationResult {
    is_authorized: bool,
    is_challenge: bool,
    details: HashMap<String, String>,
}

#[zbus::proxy(
    interface = "org.freedesktop.PolicyKit1.Authority",
    default_service = "org.freedesktop.PolicyKit1",
    default_path = "/org/freedesktop/PolicyKit1/Authority",
    gen_blocking = false
)]
trait PolkitAuthority {
    fn check_authorization(
        &self,
        subject: &PolkitSubject<'_>,
        action_id: &str,
        details: &HashMap<&str, &str>,
        flags: u32,
        cancellation_id: &str,
    ) -> zbus::Result<PolkitAuthorizationResult>;
}

/// Ask polkit whether the process behind `sender` (a unique bus name) may configure VIA devices.
async fn authorize_caller(connection: &zbus::Connection, sender: &str) -> zbus::fdo::Result<()> {
    let authority = PolkitAuthorityProxy::new(connection)
        .await
        .map_err(|e| zbus::fdo::Error::Failed(format!("polkit unavailable: {e}")))?;
    let subject = PolkitSubject {
        kind: "system-bus-name",
        details: HashMap::from([("name", Value::from(sender))]),
    };
    let result = authority
        .check_authorization(
            &subject,
            POLKIT_ACTION_CONFIGURE_VIA,
            &HashMap::new(),
            POLKIT_ALLOW_USER_INTERACTION,
            "",
        )
        .await
        .map_err(|e| zbus::fdo::Error::Failed(format!("polkit check failed: {e}")))?;
    if result.is_authorized {
        Ok(())
    } else {
        Err(zbus::fdo::Error::AccessDenied(format!(
            "polkit did not authorize {POLKIT_ACTION_CONFIGURE_VIA}"
        )))
    }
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

    /// Names of raw HID nodes that pass the VIA check. Grants no access, so no polkit check.
    fn list_via_hidraw_devices(&self) -> Vec<String> {
        let mut allowed = Vec::new();
        let Ok(entries) = std::fs::read_dir("/sys/class/hidraw") else {
            return allowed;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = format!("/dev/{name}");
            if hidraw_name_from_dev_path(&path).is_some()
                && check_via_hidraw(Path::new("/sys"), &name).is_ok()
            {
                allowed.push(path);
            }
        }
        allowed.sort();
        allowed
    }

    /// Polkit-gated: a read-write file descriptor for one VIA raw HID node (`/dev/hidrawN`).
    async fn open_via_device(
        &self,
        device: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> zbus::fdo::Result<OwnedFd> {
        let hidraw_name = hidraw_name_from_dev_path(device).ok_or_else(|| {
            zbus::fdo::Error::InvalidArgs(HidPolicyError::NotHidrawPath(device.to_string()).to_string())
        })?;
        let expected = check_via_hidraw(Path::new("/sys"), hidraw_name)
            .map_err(|e| zbus::fdo::Error::AccessDenied(e.to_string()))?;
        let sender = header
            .sender()
            .ok_or_else(|| zbus::fdo::Error::AccessDenied("caller has no bus name".into()))?
            .to_string();
        authorize_caller(connection, &sender).await?;
        let file = open_checked_hidraw(hidraw_name, expected).map_err(zbus::fdo::Error::Failed)?;
        tracing::info!(device, caller = %sender, "granted VIA raw HID access");
        Ok(OwnedFd::from(std::os::fd::OwnedFd::from(file)))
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

    /// QMK's raw HID (VIA) interface report descriptor.
    const QMK_RAW_HID_DESCRIPTOR: &[u8] = &[
        0x06, 0x60, 0xFF, 0x09, 0x61, 0xA1, 0x01, 0x09, 0x62, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x95,
        0x20, 0x75, 0x08, 0x81, 0x02, 0x09, 0x63, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x95, 0x20, 0x75,
        0x08, 0x91, 0x02, 0xC0,
    ];
    /// Start of a boot keyboard descriptor (Generic Desktop / Keyboard, Key Codes page).
    const BOOT_KEYBOARD_DESCRIPTOR: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25,
        0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0xC0,
    ];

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

    #[test]
    fn only_pure_via_report_descriptors_pass() {
        assert_eq!(report_descriptor_usage_pages(QMK_RAW_HID_DESCRIPTOR), Some(vec![0xFF60]));
        assert!(report_descriptor_is_via_only(QMK_RAW_HID_DESCRIPTOR));
        assert!(!report_descriptor_is_via_only(BOOT_KEYBOARD_DESCRIPTOR));

        // Keyboard and VIA collections on one interface still carry keystrokes.
        let composite = [BOOT_KEYBOARD_DESCRIPTOR, QMK_RAW_HID_DESCRIPTOR].concat();
        assert!(!report_descriptor_is_via_only(&composite));

        // A 4-byte Usage naming Generic Desktop / Keyboard (0x0001_0006) under the VIA page.
        assert!(!report_descriptor_is_via_only(&[0x06, 0x60, 0xFF, 0x0B, 0x06, 0x00, 0x01, 0x00]));

        // The bytes 06 60 FF inside a 4-byte Logical Maximum are data, not a Usage Page.
        assert!(!report_descriptor_is_via_only(&[0x05, 0x01, 0x27, 0x06, 0x60, 0xFF, 0x00]));

        // Long items are skipped; truncated and empty descriptors are rejected.
        assert!(report_descriptor_is_via_only(&[0xFE, 0x02, 0x10, 0xAA, 0xBB, 0x06, 0x60, 0xFF]));
        assert!(!report_descriptor_is_via_only(&[0xFE, 0x05, 0x10, 0x00]));
        assert!(!report_descriptor_is_via_only(&[0x06, 0x60]));
        assert!(!report_descriptor_is_via_only(&[]));
    }

    #[test]
    fn accepts_only_plain_hidraw_device_paths() {
        assert_eq!(hidraw_name_from_dev_path("/dev/hidraw3"), Some("hidraw3"));
        assert_eq!(hidraw_name_from_dev_path("/dev/hidraw12"), Some("hidraw12"));
        for bad in [
            "/dev/hidraw",
            "/dev/hidraw3/../sda",
            "/dev/hidrawX",
            "/dev/../dev/hidraw1",
            "dev/hidraw1",
            "/dev/input/event3",
            "/dev/hidraw123456",
        ] {
            assert_eq!(hidraw_name_from_dev_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn parses_sysfs_numbers_and_rdev() {
        assert_eq!(parse_interface_number("01\n"), Some(1));
        assert_eq!(parse_interface_number("0a"), Some(10));
        assert_eq!(parse_interface_number(""), None);
        assert_eq!(parse_dev_numbers("241:3\n"), Some((241, 3)));
        assert_eq!(parse_dev_numbers("241"), None);
        // makedev(241, 3) and makedev(241, 300) in the Linux/glibc encoding.
        assert_eq!(rdev_major_minor((241 << 8) | 3), (241, 3));
        assert_eq!(rdev_major_minor((241 << 8) | 44 | (256 << 12)), (241, 300));
    }

    struct FakeSysfs(std::path::PathBuf);

    impl Drop for FakeSysfs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `<root>/class/hidraw/hidraw3/{dev, device -> HID device}`, with the HID device inside a
    /// USB interface directory that holds `bInterfaceNumber`, like real sysfs.
    fn fake_sysfs(tag: &str, interface: &str, descriptor: &[u8]) -> FakeSysfs {
        let root = std::env::temp_dir().join(format!(
            "ultima-hid-helper-test-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let hid_device = root.join("devices/usb1/1-2/1-2:1.1/0003:3434:0121.0005");
        std::fs::create_dir_all(&hid_device).unwrap();
        std::fs::write(hid_device.join("report_descriptor"), descriptor).unwrap();
        std::fs::write(hid_device.parent().unwrap().join("bInterfaceNumber"), interface).unwrap();
        let class_dir = root.join("class/hidraw/hidraw3");
        std::fs::create_dir_all(&class_dir).unwrap();
        std::fs::write(class_dir.join("dev"), "241:3\n").unwrap();
        std::os::unix::fs::symlink(&hid_device, class_dir.join("device")).unwrap();
        FakeSysfs(root)
    }

    #[test]
    fn sysfs_check_requires_via_descriptor_on_interface_01() {
        let ok = fake_sysfs("ok", "01\n", QMK_RAW_HID_DESCRIPTOR);
        assert_eq!(check_via_hidraw(&ok.0, "hidraw3"), Ok((241, 3)));

        let wrong_interface = fake_sysfs("iface", "00\n", QMK_RAW_HID_DESCRIPTOR);
        assert_eq!(
            check_via_hidraw(&wrong_interface.0, "hidraw3"),
            Err(HidPolicyError::WrongInterface("hidraw3".into()))
        );

        let keyboard = fake_sysfs("kbd", "01\n", BOOT_KEYBOARD_DESCRIPTOR);
        assert_eq!(
            check_via_hidraw(&keyboard.0, "hidraw3"),
            Err(HidPolicyError::NotViaOnlyDescriptor("hidraw3".into()))
        );

        assert!(matches!(
            check_via_hidraw(&ok.0, "hidraw9"),
            Err(HidPolicyError::Sysfs(..))
        ));
    }
}
