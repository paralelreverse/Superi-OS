//! Connected Bluetooth devices, asked from BlueZ directly. `bluetoothctl` waits forever on a PC
//! without Bluetooth, which used to block the whole panel.

use crate::{kind, noise, ConnectedDevice};
use std::collections::HashMap;
use zbus::zvariant::{OwnedValue, Value};

type Properties = HashMap<String, OwnedValue>;

fn text(p: &Properties, key: &str) -> String {
    match p.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

fn texts(p: &Properties, key: &str) -> Vec<String> {
    p.get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
}

fn yes(p: &Properties, key: &str) -> bool {
    matches!(p.get(key).map(|v| &**v), Some(Value::Bool(true)))
}

async fn objects(system: &zbus::Connection) -> Option<HashMap<zbus::zvariant::OwnedObjectPath, HashMap<String, Properties>>> {
    // Don't start BlueZ on PCs that have no Bluetooth.
    let bus = zbus::fdo::DBusProxy::new(system).await.ok()?;
    if !bus.name_has_owner("org.bluez".try_into().ok()?).await.ok()? {
        return None;
    }
    let reply = system
        .call_method(Some("org.bluez"), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
        .await
        .ok()?;
    reply.body().deserialize().ok()
}

pub async fn connected() -> Option<Vec<ConnectedDevice>> {
    let system = zbus::Connection::system().await.ok()?;
    let mut out = Vec::new();
    for (_path, interfaces) in objects(&system).await? {
        let Some(d) = interfaces.get("org.bluez.Device1").filter(|d| yes(d, "Connected")) else {
            continue;
        };
        let address = text(d, "Address");
        let mut name = text(d, "Alias");
        if name.is_empty() {
            name = text(d, "Name");
        }
        let battery = interfaces.get("org.bluez.Battery1").and_then(|b| match b.get("Percentage").map(|v| &**v) {
            Some(Value::U8(p)) => Some(*p),
            _ => None,
        });
        out.push(ConnectedDevice {
            kind: kind::classify(&name, &text(d, "Icon")),
            noise: noise::support(&name, &address, &text(d, "Modalias"), &texts(d, "UUIDs")),
            id: address,
            name,
            battery,
            through: None,
        });
    }
    Some(out)
}

/// Whether there is a Bluetooth adapter, and whether it is on.
pub async fn adapter() -> Option<bool> {
    let system = zbus::Connection::system().await.ok()?;
    objects(&system)
        .await?
        .values()
        .find_map(|i| i.get("org.bluez.Adapter1").map(|a| yes(a, "Powered")))
}

pub async fn set_powered(on: bool) -> zbus::Result<()> {
    let system = zbus::Connection::system().await?;
    for (path, interfaces) in objects(&system).await.unwrap_or_default() {
        if interfaces.contains_key("org.bluez.Adapter1") {
            system
                .call_method(Some("org.bluez"), &path, Some("org.freedesktop.DBus.Properties"), "Set",
                    &("org.bluez.Adapter1", "Powered", Value::from(on)))
                .await?;
        }
    }
    Ok(())
}

pub async fn disconnect(address: &str) -> zbus::Result<()> {
    let system = zbus::Connection::system().await?;
    for (path, interfaces) in objects(&system).await.unwrap_or_default() {
        if interfaces.get("org.bluez.Device1").is_some_and(|d| text(d, "Address") == address) {
            system.call_method(Some("org.bluez"), &path, Some("org.bluez.Device1"), "Disconnect", &()).await?;
        }
    }
    Ok(())
}

/// The object BlueZ uses for a device, for noise control.
pub(crate) async fn device_path(system: &zbus::Connection, address: &str) -> Option<zbus::zvariant::OwnedObjectPath> {
    objects(system)
        .await?
        .into_iter()
        .find(|(_, i)| i.get("org.bluez.Device1").is_some_and(|d| text(d, "Address") == address))
        .map(|(path, _)| path)
}
