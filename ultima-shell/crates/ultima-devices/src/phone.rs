//! The phone that Proto-link is connected to, and the headphones, watches and so on connected to it.

use crate::kind::{self, DeviceKind};
use crate::ConnectedDevice;
use serde::Deserialize;

pub const SERVICE: &str = "io.github.homebound.Homebound";
pub const PATH: &str = "/io/github/homebound/Devices";
pub const INTERFACE: &str = "io.github.homebound.Devices";

#[derive(Debug, Deserialize)]
struct Phone {
    id: String,
    name: String,
    #[serde(default)]
    battery: Option<u8>,
    #[serde(default)]
    devices: Vec<Attached>,
}

#[derive(Debug, Deserialize)]
struct Attached {
    name: String,
    /// headphones, earbuds, watch, ... or empty when the phone doesn't know
    #[serde(default)]
    kind: String,
    #[serde(default)]
    battery: Option<u8>,
}

fn attached_kind(a: &Attached) -> DeviceKind {
    let told = match a.kind.as_str() {
        "headphones" => "audio-headphones",
        "headset" => "audio-headset",
        "speaker" => "audio-speakers",
        "keyboard" => "input-keyboard",
        "mouse" => "input-mouse",
        "gamepad" => "input-gaming",
        "computer" => "computer",
        _ => "",
    };
    match (a.kind.as_str(), kind::classify(&a.name, told)) {
        ("watch", _) => DeviceKind::Watch,
        ("glasses", _) => DeviceKind::Glasses,
        (_, k) => k,
    }
}

fn parse(json: &str) -> Vec<ConnectedDevice> {
    let phones: Vec<Phone> = serde_json::from_str(json).unwrap_or_default();
    let mut out = Vec::new();
    for p in phones {
        for a in &p.devices {
            out.push(ConnectedDevice {
                id: format!("{}/{}", p.id, a.name),
                name: a.name.clone(),
                kind: attached_kind(a),
                battery: a.battery,
                through: Some(p.name.clone()),
                noise: None,
            });
        }
        out.push(ConnectedDevice {
            id: p.id,
            name: p.name,
            kind: DeviceKind::Phone,
            battery: p.battery,
            through: None,
            noise: None,
        });
    }
    out
}

pub async fn devices() -> Option<Vec<ConnectedDevice>> {
    let session = zbus::Connection::session().await.ok()?;
    let bus = zbus::fdo::DBusProxy::new(&session).await.ok()?;
    // Only look; opening the corner panel must not start the app.
    if !bus.name_has_owner(SERVICE.try_into().ok()?).await.ok()? {
        return None;
    }
    let reply = session.call_method(Some(SERVICE), PATH, Some(INTERFACE), "List", &()).await.ok()?;
    let json: String = reply.body().deserialize().ok()?;
    Some(parse(&json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_and_what_is_connected_to_it() {
        let d = parse(r#"[{"id":"ab","name":"Pixel 9","battery":82,"devices":[
            {"name":"Galaxy Buds2 Pro","kind":"headset","battery":55},{"name":"Fossil Q","kind":"watch"},{"name":"Thing"}]}]"#);
        assert_eq!(d.len(), 4);
        assert_eq!((d[0].kind, d[0].battery, d[0].through.as_deref()), (DeviceKind::Earbuds, Some(55), Some("Pixel 9")));
        assert_eq!(d[1].kind, DeviceKind::Watch);
        assert_eq!(d[2].kind, DeviceKind::Other);
        assert_eq!((d[3].kind, d[3].battery, d[3].through.is_none()), (DeviceKind::Phone, Some(82), true));
        assert!(parse("not json").is_empty());
    }
}
