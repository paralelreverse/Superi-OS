//! Noise cancelling and transparency of AirPods, Galaxy Buds and Sony headphones.
//!
//! None of the makers documents this. The messages follow what these open-source projects found out:
//! librepods (AirPods), GalaxyBudsClient (Samsung) and SonyHeadphonesClient (Sony WH-1000XM3/XM4
//! generation). Other headphones are shown without controls.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoiseMode {
    Off,
    Cancelling,
    Transparency,
    Adaptive,
}

impl NoiseMode {
    pub fn label(self) -> &'static str {
        match self {
            NoiseMode::Off => "Off",
            NoiseMode::Cancelling => "Noise cancelling",
            NoiseMode::Transparency => "Transparency",
            NoiseMode::Adaptive => "Adaptive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    AirPods,
    GalaxyBuds,
    Sony,
}

/// How to reach the noise control of one connected device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoiseSupport {
    pub family: Family,
    pub address: String,
    /// Bluetooth service that takes the commands (not used for AirPods).
    pub service: String,
}

impl NoiseSupport {
    pub fn modes(&self) -> &'static [NoiseMode] {
        use NoiseMode::*;
        match self.family {
            Family::AirPods => &[Off, Cancelling, Transparency, Adaptive],
            Family::GalaxyBuds | Family::Sony => &[Off, Cancelling, Transparency],
        }
    }
}

const GALAXY_NEW: &str = "2e73a4ad-332d-41fc-90e2-16bef06523f2";
const SERIAL_PORT: &str = "00001101-0000-1000-8000-00805f9b34fb";
const SONY: &str = "96cc203e-5068-46ad-b32d-e316f5e069ba";

/// Apple's product numbers of the AirPods that have noise control: Pro, Pro 2 (both), Pro 3,
/// Max (both) and AirPods 4 with noise cancelling.
const AIRPODS_WITH_NOISE_CONTROL: [&str; 7] = ["p200E", "p2014", "p2024", "p2027", "p200A", "p201F", "p201B"];

pub fn support(name: &str, address: &str, modalias: &str, services: &[String]) -> Option<NoiseSupport> {
    let offers = |uuid: &str| services.iter().any(|s| s.eq_ignore_ascii_case(uuid));
    let lower = name.to_lowercase();
    let (family, service) = if modalias.contains("v004C") && AIRPODS_WITH_NOISE_CONTROL.iter().any(|p| modalias.contains(p)) {
        (Family::AirPods, String::new())
    } else if offers(SONY) {
        (Family::Sony, SONY.to_string())
    } else if lower.contains("buds") && offers(GALAXY_NEW) {
        (Family::GalaxyBuds, GALAXY_NEW.to_string())
    } else if lower.contains("galaxy buds pro") && offers(SERIAL_PORT) {
        (Family::GalaxyBuds, SERIAL_PORT.to_string())
    } else {
        return None;
    };
    Some(NoiseSupport { family, address: address.to_string(), service })
}

// ------------------------------------------------------------------------------ messages

const AIRPODS_HELLO: [u8; 16] = [0, 0, 4, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// Without this, AirPods ignore "adaptive".
const AIRPODS_FEATURES: [u8; 14] = [4, 0, 4, 0, 0x4d, 0, 0xff, 0, 0, 0, 0, 0, 0, 0];

fn airpods(mode: NoiseMode) -> [u8; 11] {
    let m = match mode {
        NoiseMode::Off => 1,
        NoiseMode::Cancelling => 2,
        NoiseMode::Transparency => 3,
        NoiseMode::Adaptive => 4,
    };
    [4, 0, 4, 0, 9, 0, 0x0d, m, 0, 0, 0]
}

/// CRC-16/XMODEM, as the earbuds check it.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |mut crc, b| {
        crc ^= u16::from(*b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
        crc
    })
}

fn galaxy(mode: NoiseMode) -> Vec<u8> {
    const NOISE_CONTROLS: u8 = 120;
    let m = match mode {
        NoiseMode::Off => 0,
        NoiseMode::Cancelling => 1,
        NoiseMode::Transparency => 2,
        NoiseMode::Adaptive => 3,
    };
    let body = [NOISE_CONTROLS, m];
    let mut out = vec![0xfd];
    out.extend(((body.len() + 2) as u16).to_le_bytes());
    out.extend(body);
    out.extend(crc16(&body).to_le_bytes());
    out.push(0xdd);
    out
}

fn sony(mode: NoiseMode) -> Vec<u8> {
    // [set noise/ambient, both kinds, effect, by level, dual/single, by level, normal, level]
    let command: [u8; 8] = match mode {
        NoiseMode::Off => [104, 2, 0, 1, 0, 1, 0, 0xff],
        NoiseMode::Transparency => [104, 2, 17, 1, 0, 1, 0, 15],
        NoiseMode::Cancelling | NoiseMode::Adaptive => [104, 2, 17, 1, 2, 1, 0, 0],
    };
    let mut inner = vec![12, 0]; // kind of data, sequence number
    inner.extend((command.len() as u32).to_be_bytes());
    inner.extend(command);
    inner.push(inner.iter().fold(0u8, |s, b| s.wrapping_add(*b)));
    let mut out = vec![62];
    for b in inner {
        match b {
            60..=62 => out.extend([61, b - 16]),
            _ => out.push(b),
        }
    }
    out.push(60);
    out
}

// ---------------------------------------------------------------------------- connection

pub async fn set(target: &NoiseSupport, mode: NoiseMode) -> Result<(), String> {
    match target.family {
        Family::AirPods => {
            let address = target.address.clone();
            tokio::task::spawn_blocking(move || airpods_set(&address, mode))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("The AirPods did not accept it: {e}"))
        }
        Family::GalaxyBuds => through_bluez(target, galaxy(mode)).await,
        Family::Sony => through_bluez(target, sony(mode)).await,
    }
}

fn parse_address(address: &str) -> Option<[u8; 6]> {
    let mut out = [0u8; 6];
    let mut parts = address.split(':');
    for slot in out.iter_mut().rev() {
        *slot = u8::from_str_radix(parts.next()?, 16).ok()?; // stored backwards
    }
    parts.next().is_none().then_some(out)
}

/// AirPods take commands on a raw Bluetooth channel that BlueZ has no D-Bus call for.
fn airpods_set(address: &str, mode: NoiseMode) -> std::io::Result<()> {
    #[repr(C)]
    struct SockaddrL2 {
        family: libc::sa_family_t,
        psm: u16,
        address: [u8; 6],
        cid: u16,
        address_type: u8,
    }
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, m.to_string());
    let to = SockaddrL2 {
        family: libc::AF_BLUETOOTH as libc::sa_family_t,
        psm: 0x1001u16.to_le(),
        address: parse_address(address).ok_or_else(|| bad("wrong address"))?,
        cid: 0,
        address_type: 0,
    };
    // SAFETY: plain socket calls with a correctly sized address; the descriptor is owned right away.
    let mut socket = unsafe {
        let fd = libc::socket(libc::AF_BLUETOOTH, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let owned = OwnedFd::from_raw_fd(fd);
        let limit = libc::timeval { tv_sec: 4, tv_usec: 0 };
        for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
            libc::setsockopt(fd, libc::SOL_SOCKET, option, (&raw const limit).cast(), size_of::<libc::timeval>() as u32);
        }
        if libc::connect(fd, (&raw const to).cast(), size_of::<SockaddrL2>() as u32) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        std::fs::File::from(owned)
    };
    let wanted = airpods(mode);
    socket.write_all(&AIRPODS_HELLO)?;
    std::thread::sleep(Duration::from_millis(150));
    socket.write_all(&AIRPODS_FEATURES)?;
    socket.write_all(&wanted)?;
    // They answer with the same message once the mode has changed.
    let mut buffer = [0u8; 1024];
    for _ in 0..20 {
        let n = socket.read(&mut buffer)?;
        if n >= 8 && buffer[..7] == wanted[..7] {
            return if buffer[7] == wanted[7] { Ok(()) } else { Err(bad("another mode was chosen")) };
        }
    }
    Err(bad("no answer"))
}

/// Receives the connection that BlueZ makes to a serial service of the headphones.
struct SerialProfile {
    connected: Arc<Mutex<Option<tokio::sync::oneshot::Sender<OwnedFd>>>>,
}

#[zbus::interface(name = "org.bluez.Profile1")]
impl SerialProfile {
    fn release(&self) {}

    fn new_connection(&self, _device: OwnedObjectPath, fd: zbus::zvariant::OwnedFd, _properties: HashMap<String, OwnedValue>) {
        if let Some(tx) = self.connected.lock().ok().and_then(|mut c| c.take()) {
            let _ = tx.send(fd.into());
        }
    }

    fn request_disconnection(&self, _device: OwnedObjectPath) {}
}

async fn through_bluez(target: &NoiseSupport, message: Vec<u8>) -> Result<(), String> {
    const PROFILE: &str = "/org/ultima/devices/serial";
    let failed = |e: zbus::Error| format!("The headphones can't be reached: {e}");
    let bus = zbus::Connection::system().await.map_err(failed)?;
    let device = crate::bluez::device_path(&bus, &target.address).await.ok_or("The headphones are no longer connected.")?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    bus.object_server()
        .at(PROFILE, SerialProfile { connected: Arc::new(Mutex::new(Some(tx))) })
        .await
        .map_err(failed)?;
    let options: HashMap<&str, Value> = HashMap::from([("Role", "client".into()), ("AutoConnect", false.into())]);
    let profile = ObjectPath::try_from(PROFILE).map_err(|e| e.to_string())?;
    let manager = (Some("org.bluez"), "/org/bluez", Some("org.bluez.ProfileManager1"));
    bus.call_method(manager.0, manager.1, manager.2, "RegisterProfile", &(&profile, target.service.as_str(), options))
        .await
        .map_err(failed)?;
    let result = async {
        bus.call_method(Some("org.bluez"), &device, Some("org.bluez.Device1"), "ConnectProfile", &(target.service.as_str()))
            .await
            .map_err(failed)?;
        let fd = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .map_err(|_| "The headphones did not answer in time.".to_string())?
            .map_err(|_| "The connection was refused.".to_string())?;
        tokio::task::spawn_blocking(move || {
            let mut serial = std::fs::File::from(fd);
            serial.write_all(&message)?;
            serial.flush()?;
            // Give them time to take it before the connection closes.
            std::thread::sleep(Duration::from_millis(400));
            Ok::<_, std::io::Error>(())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("The headphones did not accept it: {e}"))
    }
    .await;
    let _ = bus.call_method(manager.0, manager.1, manager.2, "UnregisterProfile", &(&profile)).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_devices_with_known_controls_get_them() {
        let none: Vec<String> = vec![];
        assert_eq!(support("Ana's AirPods", "AA", "bluetooth:v004Cp2014d0A00", &none).unwrap().family, Family::AirPods);
        assert!(support("AirPods", "AA", "bluetooth:v004Cp200Fd0A00", &none).is_none()); // AirPods 2: no noise control
        let sony = support("WH-1000XM4", "AA", "", &["96CC203E-5068-46ad-B32D-E316F5E069BA".into()]).unwrap();
        assert_eq!((sony.family, sony.modes().len()), (Family::Sony, 3));
        assert_eq!(support("Galaxy Buds2 Pro (1234)", "AA", "", &[GALAXY_NEW.into()]).unwrap().family, Family::GalaxyBuds);
        assert!(support("JBL Tune 500BT", "AA", "", &[SERIAL_PORT.into()]).is_none());
    }

    #[test]
    fn messages_match_the_documented_ones() {
        assert_eq!(airpods(NoiseMode::Transparency), [0x04, 0, 0x04, 0, 0x09, 0, 0x0d, 0x03, 0, 0, 0]);
        // CRC-16/XMODEM check value
        assert_eq!(crc16(b"123456789"), 0x31c3);
        let g = galaxy(NoiseMode::Cancelling);
        assert_eq!(g[..5], [0xfd, 4, 0, 120, 1]);
        assert_eq!((g.len(), g[7]), (8, 0xdd));
        // The receiver puts the checksum bytes the other way round behind the data and must get zero.
        assert_eq!(crc16(&[120, 1, g[6], g[5]]), 0);
        let s = sony(NoiseMode::Cancelling);
        assert_eq!(s, [62, 12, 0, 0, 0, 0, 8, 104, 2, 17, 1, 2, 1, 0, 0, 147, 60]);
        assert!(!sony(NoiseMode::Off)[1..].iter().rev().skip(1).any(|b| *b == 62 || *b == 60));
    }

    #[test]
    fn addresses_are_stored_backwards() {
        assert_eq!(parse_address("01:02:03:04:05:0A"), Some([0x0a, 5, 4, 3, 2, 1]));
        assert_eq!(parse_address("01:02"), None);
    }
}
