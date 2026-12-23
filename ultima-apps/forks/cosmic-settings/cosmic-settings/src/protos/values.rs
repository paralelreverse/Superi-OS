//! The current value of a page, shown in the list of its section: "Wi-Fi: Home", "Brightness: 80 %".
//! Asked in the background each time a section opens.

use super::tools::{out, shared};
use std::collections::HashMap;
use ultima_devices::{bluez, system};

pub type Values = HashMap<&'static str, String>;

pub async fn load() -> Values {
    let mut v = Values::new();
    let limit = ultima_devices::PATIENCE;
    let (network, bluetooth, devices, connections, sound, quiet) = tokio::join!(
        tokio::time::timeout(limit, system::network()),
        tokio::time::timeout(limit, bluez::adapter()),
        tokio::time::timeout(limit, bluez::connected()),
        out("nmcli", &["-t", "-f", "TYPE,NAME", "connection", "show", "--active"]),
        out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]),
        super::tools::call::<(), bool>("org.ultima.Hub", "/org/ultima/Hub", "GetDnd", &()),
    );
    let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();

    let connections = connections.unwrap_or_default();
    let active = |kind: &str| {
        connections.lines().find_map(|l| l.strip_prefix(kind)?.strip_prefix(':')).map(|n| n.replace("\\:", ":"))
    };
    let wifi_on = network.ok().flatten().and_then(|n| n.wifi_on).unwrap_or(false);
    let hotspot = active("802-11-wireless").as_deref() == Some("Hotspot");
    v.insert("hotspot", on_off(hotspot));
    v.insert("wifi", match active("802-11-wireless") {
        Some(name) if !hotspot => name,
        _ if wifi_on => "Not connected".into(),
        _ => "Off".into(),
    });
    v.insert("wired", active("802-3-ethernet").map_or("Not connected".into(), |_| "Connected".into()));
    v.insert("vpn", active("vpn").or_else(|| active("wireguard")).unwrap_or_else(|| "Off".into()));
    let bluetooth = bluetooth.ok().flatten();
    let names: Vec<String> = devices.ok().flatten().unwrap_or_default().into_iter().map(|d| d.name).collect();
    v.insert("bluetooth", match (bluetooth, names.as_slice()) {
        (Some(true), [one]) => one.clone(),
        (Some(true), [_, _, ..]) => format!("{} devices", names.len()),
        (Some(true), []) => "On".into(),
        _ => "Off".into(),
    });
    v.insert("airplane", on_off(!wifi_on && bluetooth != Some(true)));
    if let Some(t) = sound {
        let level = t.split_whitespace().find_map(|w| w.parse::<f32>().ok()).unwrap_or(0.0);
        v.insert("sound", if t.contains("MUTED") { "Muted".into() } else { format!("{:.0} %", level * 100.0) });
    }
    if let Ok(quiet) = quiet {
        v.insert("hub", if quiet { "Do not disturb".into() } else { "On".into() });
    }
    let phone = ultima_devices::phone::devices().await.unwrap_or_default();
    v.insert("phone", phone.into_iter().find(|d| d.through.is_none()).map_or("Not connected".into(), |d| d.name));
    v.insert("assistant", on_off(shared::flag("ai_master_enabled", true)));
    v.insert("ai-internet", on_off(shared::flag("assistant_internet_enabled", false)));
    v.insert("ai-download", super::pages::ai::installed_model().map_or("Not downloaded".into(), |m| m.name.to_string()));
    v.insert("file-search", if shared::flag("tier2_multimodal_search", false) { "Names, texts and pictures" } else { "Names and texts" }.into());
    v
}
