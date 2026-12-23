use crate::protos::extensions::State;
use crate::protos::tools::*;
use crate::protos::{Control, Group, Item, Value, group, item};
use std::time::Duration;
use ultima_devices::kind::DeviceKind;
use ultima_devices::noise::{self, NoiseMode};

pub async fn nothing(_: String, _: String, _: Value) -> Result<String, String> {
    Ok(String::new())
}

// ---------------------------------------------------------------------------- printers

pub async fn printers(_: String) -> Vec<Group> {
    let (names, standard) = tokio::join!(out("lpstat", &["-e"]), out("lpstat", &["-d"]));
    let names: Vec<String> = names.unwrap_or_default().lines().map(str::to_string).collect();
    let standard = standard.unwrap_or_default();
    let standard = standard.rsplit(": ").next().unwrap_or("").trim().to_string();
    let mut list: Vec<Item> = names
        .iter()
        .map(|n| item("", n.replace('_', " "), "", Control::Info(String::new())).icon("protos-device-printer"))
        .collect();
    if list.is_empty() {
        list.push(note("No printer found", "Turn the printer on and connect it to the same network, or to this PC with a cable."));
    }
    let mut more = Vec::new();
    if !names.is_empty() {
        more.push(item("standard", "Standard printer", "", Control::Choice {
            selected: names.iter().position(|n| *n == standard),
            options: names,
        }));
    }
    if installed("system-config-printer") {
        more.push(item("manage", "Add or change printers", "For printers that are not found by themselves", Control::Button("Open".into())));
    }
    more.push(item("scan", "Scanners", "Looking for scanners takes up to half a minute", Control::Button("Look for scanners".into())));
    vec![group("", list), group("", more)]
}

pub async fn printers_act(_: String, id: String, value: Value) -> Result<String, String> {
    match id.as_str() {
        "manage" => {
            start("system-config-printer", &[]);
            Ok(String::new())
        }
        "standard" => {
            let names = out("lpstat", &["-e"]).await.unwrap_or_default();
            let name = names.lines().nth(index(&value)).ok_or("The printer is gone.")?;
            run("lpoptions", &["-d", name]).await.map(|_| String::new())
        }
        _ => {
            let found = out_within("scanimage", &["-f", "%v %m%n"], Duration::from_secs(40)).await.unwrap_or_default();
            let found: Vec<&str> = found.lines().filter(|l| !l.is_empty()).collect();
            Ok(if found.is_empty() { "No scanner found.".into() } else { format!("Found: {}", found.join(", ")) })
        }
    }
}

// ------------------------------------------------------------------------- controllers

pub async fn controllers(_: String) -> Vec<Group> {
    let mut items: Vec<Item> = ultima_devices::connected_devices()
        .await
        .into_iter()
        .filter(|d| d.kind == DeviceKind::Gamepad)
        .map(|d| item("", d.name.clone(), d.subtitle(), Control::None).icon(d.kind.picture()))
        .collect();
    if items.is_empty() {
        items.push(note("No controller connected", "Connect one with a cable, or in Bluetooth. Xbox, PlayStation and Nintendo controllers work without setup."));
    }
    vec![group("", items)]
}

// -------------------------------------------------------------------------- brightness

pub async fn brightness(_: String) -> Vec<Group> {
    let read = |what: &str| -> Option<f32> {
        let dir = std::fs::read_dir("/sys/class/backlight").ok()?.flatten().next()?.path();
        std::fs::read_to_string(dir.join(what)).ok()?.trim().parse().ok()
    };
    let now = read("brightness").unwrap_or(1.0) / read("max_brightness").unwrap_or(1.0) * 100.0;
    vec![group("", vec![item("level", "Brightness", "", Control::Slider { min: 1.0, max: 100.0, value: now, unit: "%" })])]
}

pub async fn brightness_act(_: String, _: String, value: Value) -> Result<String, String> {
    run("brightnessctl", &["--quiet", "set", &format!("{}%", number(&value).round())]).await
}

// ----------------------------------------------------------------------- start-up sounds

pub async fn system_sounds(_: String) -> Vec<Group> {
    let on = !std::path::Path::new("/var/lib/ultima/sounds-off").exists();
    vec![group("", vec![
        item("on", "Start-up sounds", "One note at the logo, a chord at the login screen, three notes after login", Control::Toggle(on)),
        item("play", "Listen", "", Control::Button("Play".into())),
    ])]
}

pub async fn system_sounds_act(_: String, id: String, value: Value) -> Result<String, String> {
    if id == "on" {
        return helper(&["sounds", if on(&value) { "on" } else { "off" }]).await;
    }
    for name in ["start", "greeter", "login"] {
        run("pw-play", &[&format!("/usr/share/sounds/protos/{name}.wav")]).await?;
    }
    Ok(String::new())
}

// -------------------------------------------------------------------------- extensions

/// What a page of a turned off extension shows, and the last box of every extension.
fn own_box(id: &'static str) -> (bool, Group) {
    let off = State::read().is_off(id);
    let items = vec![
        item("off", "Use this extension", "", Control::Toggle(!off)),
        item("remove", "Remove", "It can be added again in the Store", Control::Button("Remove".into())),
    ];
    (off, group("Extension", items))
}

const MODES: [NoiseMode; 4] = [NoiseMode::Off, NoiseMode::Cancelling, NoiseMode::Transparency, NoiseMode::Adaptive];
const CODECS: [(&str, &str); 3] =
    [("[ ldac aac sbc_xq sbc ]", "Best sound"), ("[ aac sbc_xq sbc ]", "Balanced"), ("[ sbc_xq sbc ]", "Most reliable")];

fn codec_file() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_default().join("wireplumber/wireplumber.conf.d/50-ultima-bt-codec.conf")
}

pub async fn earbuds(_: String) -> Vec<Group> {
    let (off, own) = own_box("ext-earbuds");
    if off {
        return vec![own];
    }
    let connected = ultima_devices::bluez::connected().await.unwrap_or_default();
    let mut items = Vec::new();
    for d in connected.iter().filter(|d| matches!(d.kind, DeviceKind::Headphones | DeviceKind::Earbuds | DeviceKind::Headset)) {
        items.push(item("", d.name.clone(), d.subtitle(), Control::None).icon(d.kind.picture()));
        if let Some(s) = &d.noise {
            items.push(item(format!("noise {}", s.address), "Noise control", "", Control::Choice {
                options: s.modes().iter().map(|m| m.label().to_string()).collect(),
                selected: None,
            }));
        } else {
            items.push(note("Noise control", "Use the button on the headphones. This model cannot be controlled from a PC yet."));
        }
    }
    if items.is_empty() {
        items.push(note("No headphones connected", "Connect them in Connections, Bluetooth."));
    }
    let codec = std::fs::read_to_string(codec_file()).unwrap_or_default();
    let sound = item("codec", "Sound quality", "Used the next time the headphones connect. Choose the lower ones if the sound breaks up.", Control::Choice {
        options: CODECS.iter().map(|(_, n)| (*n).to_string()).collect(),
        selected: Some(CODECS.iter().position(|(c, _)| codec.contains(c)).unwrap_or(0)),
    });
    vec![group("", items), group("Sound", vec![sound]), own]
}

pub async fn earbuds_act(_: String, id: String, value: Value) -> Result<String, String> {
    if let Some(address) = id.strip_prefix("noise ") {
        let connected = ultima_devices::bluez::connected().await.unwrap_or_default();
        let support = connected.into_iter().filter_map(|d| d.noise).find(|s| s.address == address);
        let support = support.ok_or("The headphones are no longer connected.")?;
        noise::set(&support, MODES[index(&value).min(3)]).await?;
        return Ok("Changed.".into());
    }
    if id == "codec" {
        let list = CODECS[index(&value).min(2)].0;
        let text = format!("monitor.bluez.properties = {{\n  bluez5.enable-sbc-xq = true\n  bluez5.codecs = {list}\n}}\n");
        let file = codec_file();
        std::fs::create_dir_all(file.parent().unwrap_or(&file))
            .and_then(|()| std::fs::write(&file, text))
            .map_err(|e| format!("It could not be saved: {e}"))?;
        run("systemctl", &["--user", "restart", "wireplumber.service"]).await?;
        return Ok("Saved.".into());
    }
    own_act("ext-earbuds", &id, &value)
}

fn own_act(ext: &'static str, id: &str, value: &Value) -> Result<String, String> {
    if id == "off" {
        let mut s = State::read();
        s.set_off(ext, !on(value));
        s.save();
    }
    // "remove" is taken care of by the window, which offers to undo it.
    Ok(String::new())
}

/// Deletes what a removed extension had set, once it can no longer be undone.
pub fn forget(ext: &str) {
    match ext {
        "ext-earbuds" => {
            let _ = std::fs::remove_file(codec_file());
        }
        "ext-vr" => {
            let _ = std::fs::remove_file(runtime_file());
        }
        _ => {}
    }
}

pub async fn keyboards(_: String) -> Vec<Group> {
    let (off, own) = own_box("ext-keyboards");
    if off {
        return vec![own];
    }
    let items = vec![
        item("look", "Connected keyboard", "Looks for a keyboard that can be changed", Control::Button("Look".into())),
        item("editor", "Change keys", "Opens the VIA website. It needs a browser that can talk to USB keyboards, for example Chromium.", Control::Button("Open".into())),
    ];
    vec![group("", items), own]
}

pub async fn keyboards_act(_: String, id: String, value: Value) -> Result<String, String> {
    match id.as_str() {
        "look" => {
            let bus = zbus::Connection::system().await.map_err(|e| e.to_string())?;
            let name = "org.ultima.HidHelper";
            let reply = bus
                .call_method(Some(name), "/org/ultima/HidHelper", Some(name), "ListViaHidrawDevices", &())
                .await
                .map_err(|_| "The keyboards could not be checked.".to_string())?;
            let found = format!("{:?}", reply.body());
            Ok(if found.contains("/dev/hidraw") { "A keyboard that can be changed is connected.".into() } else { "No such keyboard is connected.".into() })
        }
        "editor" => {
            start("xdg-open", &["https://usevia.app"]);
            Ok(String::new())
        }
        _ => own_act("ext-keyboards", &id, &value),
    }
}

/// "hollering-marmot:       Logitech G Pro" -> (id, name)
fn mouse_lines(list: &str) -> Vec<(String, String)> {
    list.lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .filter(|(a, _)| !a.is_empty() && !a.contains(' '))
        .collect()
}

pub async fn mice(_: String) -> Vec<Group> {
    let (off, own) = own_box("ext-mice");
    if off {
        return vec![own];
    }
    let mut groups = Vec::new();
    for (id, name) in mouse_lines(&out("ratbagctl", &["list"]).await.unwrap_or_default()) {
        let dpi = out("ratbagctl", &[&id, "dpi", "get"]).await;
        let rate = out("ratbagctl", &[&id, "rate", "get"]).await;
        let first_number = |t: Option<String>| -> f32 {
            let t = t.unwrap_or_default();
            let digits: String = t.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0.0)
        };
        groups.push(group(name, vec![
            item(format!("dpi {id}"), "Speed", "Higher is faster", Control::Slider { min: 200.0, max: 8000.0, value: first_number(dpi).max(200.0), unit: "dpi" }),
            item(format!("rate {id}"), "Report rate", "Higher is smoother and uses more battery", Control::Choice {
                options: ["125", "250", "500", "1000"].iter().map(|r| format!("{r} a second")).collect(),
                selected: [125.0, 250.0, 500.0, 1000.0].iter().position(|r| (*r - first_number(rate.clone())).abs() < 1.0),
            }),
        ]));
    }
    if groups.is_empty() {
        groups.push(group("", vec![note("No gaming mouse found", "Many Logitech, Razer, SteelSeries and Roccat mice can be changed here.")]));
    }
    groups.push(own);
    groups
}

pub async fn mice_act(_: String, id: String, value: Value) -> Result<String, String> {
    if let Some(mouse) = id.strip_prefix("dpi ") {
        let steps = ((number(&value) / 50.0).round() * 50.0) as u32;
        return run("ratbagctl", &[mouse, "dpi", "set", &steps.to_string()]).await.map(|_| String::new());
    }
    if let Some(mouse) = id.strip_prefix("rate ") {
        let rate = ["125", "250", "500", "1000"][index(&value).min(3)];
        return run("ratbagctl", &[mouse, "rate", "set", rate]).await.map(|_| String::new());
    }
    own_act("ext-mice", &id, &value)
}

const RUNTIMES: [(&str, &str); 3] =
    [("/usr/share/openxr/1/openxr_wivrn.json", "WiVRn (Quest and other wireless headsets)"), ("/usr/share/openxr/1/openxr_monado.json", "Monado (headsets with a cable)"), ("/usr/share/openxr/1/openxr_alvr.json", "ALVR")];

fn runtime_file() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_default().join("openxr/1/active_runtime.json")
}

pub async fn vr(_: String) -> Vec<Group> {
    let (off, own) = own_box("ext-vr");
    if off {
        return vec![own];
    }
    let now = std::fs::read_link(runtime_file()).unwrap_or_default();
    let there: Vec<_> = RUNTIMES.iter().filter(|(p, _)| std::path::Path::new(p).exists()).collect();
    let items = if there.is_empty() {
        vec![item("store", "No headset program installed", "Install WiVRn from the Store for a Quest or another wireless headset", Control::Button("Open the Store".into()))]
    } else {
        vec![item("runtime", "Headset program", "", Control::Choice {
            options: there.iter().map(|(_, n)| (*n).to_string()).collect(),
            selected: there.iter().position(|(p, _)| std::path::Path::new(p) == now),
        })]
    };
    vec![group("", items), own]
}

pub async fn vr_act(_: String, id: String, value: Value) -> Result<String, String> {
    match id.as_str() {
        "store" => {
            start("cosmic-store", &[]);
            Ok(String::new())
        }
        "runtime" => {
            let there: Vec<_> = RUNTIMES.iter().filter(|(p, _)| std::path::Path::new(p).exists()).collect();
            let (target, _) = there.get(index(&value)).ok_or("It is no longer installed.")?;
            let file = runtime_file();
            let _ = std::fs::remove_file(&file);
            std::fs::create_dir_all(file.parent().unwrap_or(&file))
                .and_then(|()| std::os::unix::fs::symlink(target, &file))
                .map(|()| String::new())
                .map_err(|e| format!("It could not be saved: {e}"))
        }
        _ => own_act("ext-vr", &id, &value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_mice() {
        let l = mouse_lines("singing-gundi:       Logitech G Pro Wireless\nNo devices available.\n");
        assert_eq!(l, [("singing-gundi".to_string(), "Logitech G Pro Wireless".to_string())]);
    }
}
