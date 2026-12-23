//! When headphones or a gaming mouse are connected for the first time, tells the person once that Settings
//! has a page for them. It is never added unasked.

use crate::kind::DeviceKind;
use crate::ConnectedDevice;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("ultima/extensions.json"))
}

fn extension_for(d: &ConnectedDevice) -> Option<(&'static str, &'static str)> {
    let name = d.name.to_lowercase();
    match d.kind {
        DeviceKind::Headphones | DeviceKind::Earbuds | DeviceKind::Headset if d.through.is_none() => {
            Some(("ext-earbuds", "noise control and sound quality"))
        }
        DeviceKind::Mouse if ["logitech g", "razer", "steelseries", "roccat", "glorious"].iter().any(|m| name.contains(m)) => {
            Some(("ext-mice", "speed and report rate"))
        }
        _ => None,
    }
}

/// The first device whose extension was neither added nor offered, and the file with that remembered.
fn next_offer(devices: &[ConnectedDevice], state: &Value) -> Option<(usize, Value)> {
    let has = |key: &str, id: &str| state[key].as_array().is_some_and(|a| a.iter().any(|v| v == id));
    let (n, id) = devices
        .iter()
        .enumerate()
        .filter_map(|(n, d)| Some((n, extension_for(d)?.0)))
        .find(|(_, id)| !has("installed", id) && !has("offered", id))?;
    let mut new = if state.is_object() { state.clone() } else { json!({}) };
    let mut offered = new["offered"].as_array().cloned().unwrap_or_default();
    offered.push(json!(id));
    new["offered"] = json!(offered);
    Some((n, new))
}

pub async fn offer_extensions() {
    let devices = crate::connected_devices().await;
    let Some(path) = file() else { return };
    let state = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let Some((n, new)) = next_offer(&devices, &state) else { return };
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    // Remembered first: asking twice would be worse than not asking.
    if std::fs::write(&path, new.to_string()).is_err() {
        return;
    }
    let d = &devices[n];
    let what = extension_for(d).map_or("", |e| e.1);
    let text = format!("Settings can get a page for it: {what}.");
    let (name, icon) = (d.name.clone(), d.kind.picture());
    std::thread::spawn(move || {
        let said = Command::new("notify-send")
            .args(["--app-name=Settings", "--action=show=Show in Store", "--expire-time=15000", "--icon", icon, &name, &text])
            .output();
        if said.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "show") {
            crate::run::start("cosmic-store", &["settings-extensions"]);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, kind: DeviceKind) -> ConnectedDevice {
        ConnectedDevice { id: name.into(), name: name.into(), kind, battery: None, through: None, noise: None }
    }

    #[test]
    fn offers_each_extension_once() {
        let d = [device("Dell Mouse", DeviceKind::Mouse), device("WH-1000XM4", DeviceKind::Headphones), device("Razer Viper", DeviceKind::Mouse)];
        let (n, state) = next_offer(&d, &json!({"installed": [], "off": []})).unwrap();
        assert_eq!((n, state["offered"][0].as_str()), (1, Some("ext-earbuds")));
        let (n, state) = next_offer(&d, &state).unwrap();
        assert_eq!(n, 2);
        assert!(next_offer(&d, &state).is_none());
        assert!(next_offer(&d[1..2], &json!({"installed": ["ext-earbuds"]})).is_none());
    }
}
