use crate::protos::tools::*;
use crate::protos::{Control, Group, Value, group, item};
use ultima_devices::{bluez, system};

// ------------------------------------------------------------------------------ hotspot

async fn hotspot_on() -> bool {
    out("nmcli", &["-t", "-f", "NAME", "connection", "show", "--active"])
        .await
        .is_some_and(|t| t.lines().any(|l| l == "Hotspot"))
}

async fn hotspot_value(field: &str) -> String {
    out("nmcli", &["-s", "-g", field, "connection", "show", "Hotspot"]).await.unwrap_or_default().trim().to_string()
}

pub async fn hotspot(_: String) -> Vec<Group> {
    let (on, name, password) = tokio::join!(
        hotspot_on(),
        hotspot_value("802-11-wireless.ssid"),
        hotspot_value("802-11-wireless-security.psk"),
    );
    let known = !name.is_empty();
    let mut items = vec![item("on", "Hotspot", "Other devices can use this PC's internet", Control::Toggle(on))];
    if known {
        items.push(item("name", "Name", "", Control::Text { value: name, hint: "Name".into(), secret: false }));
        items.push(item(
            "password",
            "Password",
            "At least 8 characters",
            Control::Text { value: password, hint: "Password".into(), secret: false },
        ));
    }
    let hint = note(
        "Good to know",
        "Most Wi-Fi adapters cannot be connected to a Wi-Fi and be a hotspot at the same time. Use a network cable for this PC.",
    );
    vec![group("", items), group("", vec![hint])]
}

pub async fn hotspot_act(_: String, id: String, value: Value) -> Result<String, String> {
    match id.as_str() {
        "on" if on(&value) => {
            if hotspot_value("802-11-wireless.ssid").await.is_empty() {
                run("nmcli", &["device", "wifi", "hotspot"]).await?;
            } else {
                run("nmcli", &["connection", "up", "Hotspot"]).await?;
            }
        }
        "on" => {
            run("nmcli", &["connection", "down", "Hotspot"]).await?;
        }
        _ => {
            let text = typed(value);
            let field = if id == "name" { "802-11-wireless.ssid" } else { "802-11-wireless-security.psk" };
            if id == "name" && (text.is_empty() || text.len() > 32) {
                return Err("The name needs 1 to 32 characters.".into());
            }
            if id == "password" && !(8..=63).contains(&text.len()) {
                return Err("The password needs 8 to 63 characters.".into());
            }
            run("nmcli", &["connection", "modify", "Hotspot", field, &text]).await?;
            if hotspot_on().await {
                run("nmcli", &["connection", "up", "Hotspot"]).await?;
            }
        }
    }
    Ok(String::new())
}

// -------------------------------------------------------------------------------- phone

pub async fn phone(_: String) -> Vec<Group> {
    let found = ultima_devices::phone::devices().await.unwrap_or_default();
    let mut items: Vec<_> = found
        .iter()
        .map(|d| {
            let value = d.battery.map_or(String::new(), |b| format!("{b} %"));
            let place = if d.through.is_some() { d.subtitle() } else { "Connected".into() };
            item("", d.name.as_str(), place, Control::Info(value)).icon(d.kind.picture())
        })
        .collect();
    if items.is_empty() {
        items.push(note("No phone connected", "Open Proto-link to connect one. Phone and PC have to be in the same network."));
    }
    items.push(item("open", "Proto-link", "The app that unites all of your devices", Control::Button("Open".into())));
    vec![group("", items)]
}

pub async fn phone_act(_: String, _: String, _: Value) -> Result<String, String> {
    run("gapplication", &["launch", ultima_devices::phone::SERVICE]).await
}

// ------------------------------------------------------------------------------- proxy

const PROXY: &str = "org.gnome.system.proxy";
const PRIVATE_DNS: [(&str, &str); 4] =
    [("off", "Off"), ("cloudflare", "Cloudflare"), ("quad9", "Quad9 (blocks known bad sites)"), ("google", "Google")];

async fn setting(schema: &str, key: &str) -> String {
    out("gsettings", &["get", schema, key]).await.unwrap_or_default().trim().trim_matches('\'').to_string()
}

pub async fn proxy(_: String) -> Vec<Group> {
    let mode = setting(PROXY, "mode").await;
    let modes = ["none", "manual", "auto"];
    let mut items = vec![item("mode", "Proxy", "Only if your company or school asks for one", Control::Choice {
        options: vec!["None".into(), "Enter it".into(), "By an address (PAC)".into()],
        selected: modes.iter().position(|m| *m == mode),
    })];
    if mode == "manual" {
        let host = setting("org.gnome.system.proxy.http", "host").await;
        let port = setting("org.gnome.system.proxy.http", "port").await;
        items.push(item("host", "Address", "", Control::Text { value: host, hint: "proxy.example.com".into(), secret: false }));
        items.push(item("port", "Port", "", Control::Text { value: port, hint: "8080".into(), secret: false }));
    } else if mode == "auto" {
        let url = setting(PROXY, "autoconfig-url").await;
        items.push(item("url", "Address", "", Control::Text { value: url, hint: "https://…/proxy.pac".into(), secret: false }));
    }
    let chosen = std::fs::read_to_string("/etc/systemd/resolved.conf.d/60-ultima-private-dns.conf").unwrap_or_default();
    let selected = PRIVATE_DNS.iter().position(|(id, _)| chosen.lines().any(|l| l == format!("# {id}"))).unwrap_or(0);
    let dns = item("dns", "Private DNS", "Hides which sites you open from your internet provider", Control::Choice {
        options: PRIVATE_DNS.iter().map(|(_, name)| (*name).to_string()).collect(),
        selected: Some(selected),
    });
    vec![group("Proxy", items), group("Private DNS", vec![dns])]
}

pub async fn proxy_act(_: String, id: String, value: Value) -> Result<String, String> {
    match id.as_str() {
        "mode" => {
            let mode = ["none", "manual", "auto"][index(&value).min(2)];
            run("gsettings", &["set", PROXY, "mode", mode]).await
        }
        "url" => run("gsettings", &["set", PROXY, "autoconfig-url", &typed(value)]).await,
        "dns" => helper(&["private-dns", PRIVATE_DNS[index(&value).min(3)].0]).await,
        key => {
            let text = typed(value);
            if key == "port" && text.parse::<u16>().is_err() {
                return Err("The port is a number between 1 and 65535.".into());
            }
            for part in ["http", "https"] {
                run("gsettings", &["set", &format!("org.gnome.system.proxy.{part}"), key, &text]).await?;
            }
            Ok(String::new())
        }
    }
}

// ----------------------------------------------------------------------------- airplane

pub async fn airplane(_: String) -> Vec<Group> {
    let (network, bluetooth) = tokio::join!(system::network(), bluez::adapter());
    let wifi = network.and_then(|n| n.wifi_on).unwrap_or(false);
    let on = !wifi && bluetooth != Some(true);
    vec![group("", vec![item("on", "Airplane mode", "Wi-Fi, Bluetooth and mobile network off. A network cable goes on working.", Control::Toggle(on))])]
}

pub async fn airplane_act(_: String, _: String, value: Value) -> Result<String, String> {
    let off = on(&value);
    let radios = run("nmcli", &["radio", "all", if off { "off" } else { "on" }]).await;
    if bluez::adapter().await.is_some() {
        bluez::set_powered(!off).await.map_err(|_| "Bluetooth could not be switched.".to_string())?;
    }
    radios
}
