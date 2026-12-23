//! What is connected to this PC, or to the phone that Proto-link is connected to: Bluetooth and USB
//! devices with their kind, a picture, the battery, and noise control where we know how to talk to them.
//!
//! Nothing here blocks: system services are asked over D-Bus with a time limit, and slow programs run on
//! their own thread and are stopped when they take too long.

pub mod bluez;
pub mod input;
pub mod kind;
pub mod noise;
pub mod offer;
pub mod phone;
pub mod run;
pub mod system;

use kind::DeviceKind;
use noise::NoiseSupport;
use std::time::Duration;

/// How long one service may take to answer before the panel goes on without it.
pub const PATIENCE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectedDevice {
    /// Stays the same while the device is connected.
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub battery: Option<u8>,
    /// The phone this device is connected to; `None` when it is connected to this PC.
    pub through: Option<String>,
    pub noise: Option<NoiseSupport>,
}

impl ConnectedDevice {
    /// "Headphones · 80 %" or "Watch · on Pixel 9".
    pub fn subtitle(&self) -> String {
        let mut parts = vec![self.kind.label().to_string()];
        if let Some(b) = self.battery {
            parts.push(format!("{b} %"));
        }
        if let Some(phone) = &self.through {
            parts.push(format!("on {phone}"));
        }
        parts.join(" · ")
    }
}

async fn soon<T: Default>(what: &str, f: impl std::future::Future<Output = Option<T>>) -> T {
    match tokio::time::timeout(PATIENCE, f).await {
        Ok(v) => v.unwrap_or_default(),
        Err(_) => {
            tracing::warn!("{what} did not answer in time");
            T::default()
        }
    }
}

/// Everything that is connected right now, the most interesting things first.
pub async fn connected_devices() -> Vec<ConnectedDevice> {
    let (bluetooth, powered, phone) = tokio::join!(
        soon("Bluetooth", bluez::connected()),
        soon("UPower", system::powered_devices()),
        soon("Proto-link", phone::devices()),
    );
    merge(bluetooth, powered, input::plugged_in(), phone)
}

/// Joins the sources. The same mouse can be known to several of them.
pub fn merge(
    bluetooth: Vec<ConnectedDevice>,
    powered: Vec<ConnectedDevice>,
    plugged: Vec<ConnectedDevice>,
    phone: Vec<ConnectedDevice>,
) -> Vec<ConnectedDevice> {
    let mut all: Vec<ConnectedDevice> = Vec::new();
    for d in bluetooth.into_iter().chain(powered).chain(plugged).chain(phone) {
        let known = all.iter_mut().find(|o| {
            o.through == d.through && (same_name(&o.name, &d.name) || o.id == d.id)
        });
        match known {
            Some(old) => {
                old.battery = old.battery.or(d.battery);
                if old.kind == DeviceKind::Other {
                    old.kind = d.kind;
                }
            }
            None => all.push(d),
        }
    }
    all.sort_by(|a, b| {
        (a.kind.rank(), a.through.is_some(), a.name.to_lowercase())
            .cmp(&(b.kind.rank(), b.through.is_some(), b.name.to_lowercase()))
    });
    all
}

fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || (a.len() > 5 && b.contains(&a)) || (b.len() > 5 && a.contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn device(id: &str, name: &str, kind: DeviceKind) -> ConnectedDevice {
        ConnectedDevice { id: id.into(), name: name.into(), kind, battery: None, through: None, noise: None }
    }

    #[test]
    fn the_same_device_from_two_sources_is_shown_once() {
        let bt = vec![device("AA", "MX Master 3S", DeviceKind::Mouse)];
        let mut up = device("up", "Logitech MX Master 3S", DeviceKind::Mouse);
        up.battery = Some(70);
        let all = merge(bt, vec![up], vec![device("usb", "Logitech USB Receiver", DeviceKind::Other)], vec![]);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "MX Master 3S");
        assert_eq!(all[0].battery, Some(70));
    }

    #[test]
    fn the_same_headphones_on_phone_and_pc_are_two_connections() {
        let mut on_phone = device("p", "Galaxy Buds2 Pro", DeviceKind::Earbuds);
        on_phone.through = Some("Pixel 9".into());
        on_phone.battery = Some(55);
        assert_eq!(on_phone.subtitle(), "Earbuds · 55 % · on Pixel 9");
        let all = merge(vec![device("AA", "Galaxy Buds2 Pro", DeviceKind::Earbuds)], vec![], vec![], vec![on_phone]);
        assert_eq!(all.len(), 2);
        assert!(all[0].through.is_none());
    }

    #[tokio::test]
    async fn a_silent_service_is_given_up() {
        let started = std::time::Instant::now();
        let nothing: Vec<u8> = soon("test", std::future::pending()).await;
        assert!(nothing.is_empty());
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
