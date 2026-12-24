use crate::protos::tools::*;
use crate::protos::{Control, Group, Value, group, item};

const ZONES: [(&str, &str); 3] = [
    ("home", "Home: devices in your network can find this PC"),
    ("public", "Public: this PC stays hidden"),
    ("block", "Closed: nothing gets in"),
];

pub async fn firewall(_: String) -> Vec<Group> {
    let zone = out("firewall-cmd", &["--get-default-zone"]).await;
    let Some(zone) = zone else {
        return vec![group("", vec![note("The firewall is not running", "Restart the PC. If this stays, use Go back to an earlier version.")])];
    };
    let zone = zone.trim();
    // Fedora's own standard zone is as open as "home" for our purposes.
    let selected = ZONES.iter().position(|(z, _)| *z == zone).or(Some(0));
    vec![group("", vec![
        item("zone", "Where are you?", "Proto-link, printers and sharing need Home", Control::Choice {
            options: ZONES.iter().map(|(_, n)| (*n).to_string()).collect(),
            selected,
        }),
        note("Going out always works", "The firewall only decides who may reach this PC, not what this PC may reach."),
    ])]
}

pub async fn firewall_act(_: String, _: String, value: Value) -> Result<String, String> {
    run("firewall-cmd", &[&format!("--set-default-zone={}", ZONES[index(&value).min(2)].0)]).await.map(|_| String::new())
}

/// The last byte of the firmware's variable says whether Secure Boot is on.
fn secure_boot() -> Option<bool> {
    let vars = std::fs::read_dir("/sys/firmware/efi/efivars").ok()?;
    let file = vars.flatten().find(|e| e.file_name().to_string_lossy().starts_with("SecureBoot-"))?;
    Some(std::fs::read(file.path()).ok()?.last() == Some(&1))
}

pub async fn protection(_: String) -> Vec<Group> {
    // Not "--state": the firewall wants the administrator's password for that question.
    let (disks, zone) = tokio::join!(out("lsblk", &["-rno", "TYPE"]), out("firewall-cmd", &["--get-default-zone"]));
    let encrypted = disks.unwrap_or_default().lines().any(|l| l == "crypt");
    let good = |yes: bool, a: &str, b: &str| Control::Info(if yes { a } else { b }.to_string());
    vec![group("", vec![
        item("", "Disk encryption", "Without it, somebody who takes the disk can read your files. It can only be chosen while installing.", good(encrypted, "On", "Off")),
        item("", "Secure Boot", "Stops changed systems from starting. NVIDIA's own driver and the one for some Broadcom Wi-Fi chips need it off. If Windows is on this PC too, save its BitLocker recovery key before you change this.", match secure_boot() {
            Some(on) => good(on, "On", "Off"),
            None => Control::Info("Not on this PC".into()),
        }),
        item("", "Firewall", "", good(zone.is_some(), "On", "Off")),
        item("", "Protected system files", "Programs cannot change the system itself", Control::Info("On".into())),
    ])]
}
