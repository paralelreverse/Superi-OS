//! Network, battery and wireless devices as the system services see them.

use crate::kind;
use crate::ConnectedDevice;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

/// What the symbol in the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Network {
    #[default]
    Offline,
    Cable,
    /// Signal strength in percent.
    Wifi(u8),
    /// Phone tethering, mobile network, VPN only, ...
    Other,
}

impl Network {
    pub fn icon(self) -> &'static str {
        match self {
            Network::Offline => "network-offline-symbolic",
            Network::Cable => "network-wired-symbolic",
            Network::Wifi(s) if s >= 75 => "network-wireless-signal-excellent-symbolic",
            Network::Wifi(s) if s >= 50 => "network-wireless-signal-good-symbolic",
            Network::Wifi(s) if s >= 25 => "network-wireless-signal-ok-symbolic",
            Network::Wifi(_) => "network-wireless-signal-weak-symbolic",
            Network::Other => "network-cellular-connected-symbolic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Network::Offline => "Not connected",
            Network::Cable => "Connected by cable",
            Network::Wifi(_) => "Connected by Wi-Fi",
            Network::Other => "Connected",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkState {
    pub network: Network,
    /// `None` when this PC has no Wi-Fi at all.
    pub wifi_on: Option<bool>,
}

const NM: &str = "org.freedesktop.NetworkManager";

async fn property<T>(bus: &zbus::Connection, service: &str, path: &str, interface: &str, name: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    let reply = bus
        .call_method(Some(service), path, Some("org.freedesktop.DBus.Properties"), "Get", &(interface, name))
        .await
        .ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    T::try_from(value).ok()
}

pub async fn network() -> Option<NetworkState> {
    let bus = zbus::Connection::system().await.ok()?;
    let root = "/org/freedesktop/NetworkManager";
    let kind: String = property(&bus, NM, root, NM, "PrimaryConnectionType").await.unwrap_or_default();
    let devices: Vec<OwnedObjectPath> = {
        let reply = bus.call_method(Some(NM), root, Some(NM), "GetDevices", &()).await.ok()?;
        reply.body().deserialize().ok()?
    };
    let mut wifi_device = None;
    for d in &devices {
        let device_type: u32 = property(&bus, NM, d.as_str(), "org.freedesktop.NetworkManager.Device", "DeviceType").await.unwrap_or(0);
        if device_type == 2 {
            wifi_device = Some(d.clone());
            break;
        }
    }
    let wifi_on = match wifi_device {
        Some(_) => Some(property(&bus, NM, root, NM, "WirelessEnabled").await.unwrap_or(false)),
        None => None,
    };
    let network = match kind.as_str() {
        "" => Network::Offline,
        "802-3-ethernet" => Network::Cable,
        "802-11-wireless" => {
            let mut strength = 60;
            if let Some(d) = wifi_device {
                let ap: Option<OwnedObjectPath> =
                    property(&bus, NM, d.as_str(), "org.freedesktop.NetworkManager.Device.Wireless", "ActiveAccessPoint").await;
                if let Some(ap) = ap.filter(|p| p.as_str() != "/") {
                    strength = property(&bus, NM, ap.as_str(), "org.freedesktop.NetworkManager.AccessPoint", "Strength").await.unwrap_or(strength);
                }
            }
            Network::Wifi(strength)
        }
        _ => Network::Other,
    };
    Some(NetworkState { network, wifi_on })
}

pub async fn set_wifi(on: bool) -> zbus::Result<()> {
    let bus = zbus::Connection::system().await?;
    bus.call_method(Some(NM), "/org/freedesktop/NetworkManager", Some("org.freedesktop.DBus.Properties"), "Set",
        &(NM, "WirelessEnabled", zbus::zvariant::Value::from(on))).await?;
    Ok(())
}

const UPOWER: &str = "org.freedesktop.UPower";

/// Wireless mice, keyboards, controllers and phones that report a battery.
pub async fn powered_devices() -> Option<Vec<ConnectedDevice>> {
    let bus = zbus::Connection::system().await.ok()?;
    let reply = bus.call_method(Some(UPOWER), "/org/freedesktop/UPower", Some(UPOWER), "EnumerateDevices", &()).await.ok()?;
    let paths: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
    let mut out = Vec::new();
    for p in paths {
        let get = |name: &'static str| (p.as_str(), "org.freedesktop.UPower.Device", name);
        let (path, iface, name) = get("Type");
        let kind_number: u32 = property(&bus, UPOWER, path, iface, name).await.unwrap_or(0);
        // 0 unknown, 1 mains, 2 this PC's battery, 3 UPS, 4 a screen
        if kind_number <= 4 {
            continue;
        }
        let icon = match kind_number {
            5 => "input-mouse",
            6 => "input-keyboard",
            8 => "phone",
            10 => "input-tablet",
            12 => "input-gaming",
            13 => "input-tablet",
            17 => "audio-headset",
            18 => "audio-speakers",
            19 => "audio-headphones",
            _ => "",
        };
        let model: String = property(&bus, UPOWER, p.as_str(), "org.freedesktop.UPower.Device", "Model").await.unwrap_or_default();
        let percent: f64 = property(&bus, UPOWER, p.as_str(), "org.freedesktop.UPower.Device", "Percentage").await.unwrap_or(0.0);
        if model.is_empty() {
            continue;
        }
        out.push(ConnectedDevice {
            id: p.as_str().to_string(),
            kind: kind::classify(&model, icon),
            name: model,
            battery: (percent > 0.0).then_some(percent.round().clamp(0.0, 100.0) as u8),
            through: None,
            noise: None,
        });
    }
    Some(out)
}

/// Icon for this PC's own battery.
pub fn battery_icon(percent: u8, charging: bool) -> String {
    let level = (f32::from(percent.min(100)) / 10.0).round() as u8 * 10;
    format!("battery-level-{level}{}-symbolic", if charging { "-charging" } else { "" })
}

pub fn volume_icon(percent: f32, muted: bool) -> &'static str {
    match percent {
        _ if muted => "audio-volume-muted-symbolic",
        p if p < 1.0 => "audio-volume-muted-symbolic",
        p if p < 34.0 => "audio-volume-low-symbolic",
        p if p < 67.0 => "audio-volume-medium-symbolic",
        _ => "audio-volume-high-symbolic",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_follow_the_real_state() {
        assert_eq!(Network::Cable.icon(), "network-wired-symbolic");
        assert_eq!(Network::Offline.icon(), "network-offline-symbolic");
        assert_eq!(Network::Wifi(80).icon(), "network-wireless-signal-excellent-symbolic");
        assert_eq!(Network::Wifi(10).icon(), "network-wireless-signal-weak-symbolic");
        assert_eq!(battery_icon(83, false), "battery-level-80-symbolic");
        assert_eq!(battery_icon(100, true), "battery-level-100-charging-symbolic");
        assert_eq!(volume_icon(50.0, true), "audio-volume-muted-symbolic");
        assert_eq!(volume_icon(80.0, false), "audio-volume-high-symbolic");
    }
}
