//! Apps, what they may do, and removing them. The rules are kept and enforced by `org.ultima.Secpak`.

use crate::protos::tools::*;
use crate::protos::{Control, Group, Item, Value, group, item};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

const SECPAK: (&str, &str) = ("org.ultima.Secpak", "/org/ultima/Secpak");
const MIC_CAMERA: [(&str, &str); 3] = [("Deny", "Never"), ("FocusedOnly", "While you use it"), ("WhileOpen", "While it is open")];

#[derive(Clone, Debug)]
struct App {
    id: String,
    name: String,
    policy: Json,
}

fn kind(id: &str) -> &'static str {
    match id.split_once(':').map(|(k, _)| k) {
        Some("bottle") => "BottlesWine",
        Some("umu") => "UmuGame",
        Some("android") => "Android",
        _ => "Flatpak",
    }
}

/// The rules an app has as long as nobody changed them. The same as in `ultima-security-core`.
fn standard_policy(id: &str) -> Json {
    let kind = kind(id);
    json!({
        "app_id": id,
        "runtime": kind,
        "network_enabled": kind != "BottlesWine" && kind != "Android",
        "storage_preset": if kind == "UmuGame" { json!({"CustomFolder": "~/Games"}) } else { json!("NoFiles") },
        "persist_compat_reset": false,
        "mic_policy": "FocusedOnly",
        "camera_policy": "Deny",
        "background_access": false,
        "cgroup_scope_hint": null,
        "prefer_wayland_driver": kind == "BottlesWine",
    })
}

/// Entries that Windows and Android apps get in the menu: (id, name).
fn menu_entries(prefix: &str) -> Vec<(String, String)> {
    let dir = dirs::data_dir().unwrap_or_default().join("applications");
    let mut found = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // "--" marks further programs of the same app.
        let file = e.file_name().to_string_lossy().into_owned();
        if !file.starts_with(prefix) || !file.ends_with(".desktop") || file.contains("--") {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        let line = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(|v| v.trim().to_string());
        if let Some(id) = line("X-Ultima-AppId=") {
            found.push((id.clone(), line("Name=").unwrap_or(id)));
        }
    }
    found
}

const WINDOWS: &str = "ultima-winapp-";
const ANDROID: &str = "ultima-android-";

/// The name of its picture. Flatpaks call it like the app, the others say it in their menu entry.
fn picture(id: &str) -> String {
    let file = match id.split_once(':') {
        Some(("android", package)) => format!("{ANDROID}{package}.desktop"),
        Some((_, slug)) => format!("{WINDOWS}{slug}.desktop"),
        None => return id.to_string(),
    };
    let text = std::fs::read_to_string(dirs::data_dir().unwrap_or_default().join("applications").join(file)).unwrap_or_default();
    text.lines().find_map(|l| l.strip_prefix("Icon=")).unwrap_or("application-x-executable").to_string()
}

/// What is said beside the name.
fn origin(id: &str) -> String {
    match kind(id) {
        "Android" => "Android app".into(),
        "Flatpak" => String::new(),
        _ => "Windows app".into(),
    }
}

/// Android apps get neither a microphone nor a camera here, so there is nothing to allow.
fn has(id: &str, key: &str) -> bool {
    kind(id) != "Android" || !matches!(key, "mic_policy" | "camera_policy")
}

/// Every app that is not part of the system: id and name.
pub async fn names() -> BTreeMap<String, String> {
    let list = out("flatpak", &["list", "--app", "--columns=application,name"]).await.unwrap_or_default();
    let mut all = parse_list(&list);
    all.extend(menu_entries(WINDOWS));
    all.extend(menu_entries(ANDROID));
    all
}

fn parse_list(list: &str) -> BTreeMap<String, String> {
    list.lines()
        .filter_map(|l| {
            let (id, name) = l.trim().split_once('\t').unwrap_or((l.trim(), l.trim()));
            (!id.is_empty()).then(|| (id.trim().to_string(), name.trim().to_string()))
        })
        .collect()
}

async fn apps() -> Result<Vec<App>, String> {
    let (names, policies) = tokio::join!(names(), call::<(), String>(SECPAK.0, SECPAK.1, "ListPolicies", &()));
    let policies: Vec<Json> = serde_json::from_str(&policies?).unwrap_or_default();
    let mut all: Vec<App> = names
        .into_iter()
        .map(|(id, name)| {
            let policy = policies.iter().find(|p| p["app_id"] == *id).cloned().unwrap_or_else(|| standard_policy(&id));
            App { id, name, policy }
        })
        .collect();
    all.sort_by_key(|a| a.name.to_lowercase());
    Ok(all)
}

fn failed(e: &str) -> Vec<Group> {
    vec![group("", vec![note("The apps could not be read", e)])]
}

fn choice(options: &[(&str, &str)], now: &Json) -> Control {
    Control::Choice {
        options: options.iter().map(|(_, n)| (*n).to_string()).collect(),
        selected: options.iter().position(|(id, _)| now == id),
    }
}

const FILES: [(&str, &str); 5] = [
    ("NoFiles", "Only files you open"),
    ("MusicRo", "Look at Music"),
    ("MusicRw", "Look at and change Music"),
    ("MediaRo", "Look at Music, Pictures and Videos"),
    ("FullHome", "All your files"),
];

fn files_choice(p: &Json) -> Control {
    if let Some(folder) = p["storage_preset"]["CustomFolder"].as_str() {
        let mut options: Vec<String> = FILES.iter().map(|(_, n)| (*n).to_string()).collect();
        options.push(format!("Only {folder}"));
        return Control::Choice { selected: Some(options.len() - 1), options };
    }
    choice(&FILES, &p["storage_preset"])
}

// ----------------------------------------------------------------------------- all apps

pub async fn all(arg: String) -> Vec<Group> {
    let apps = match apps().await {
        Ok(a) => a,
        Err(e) => return failed(&e),
    };
    if arg.is_empty() {
        let items: Vec<Item> = apps
            .iter()
            .map(|a| item(a.id.as_str(), a.name.as_str(), "", Control::Enter(origin(&a.id))).icon(picture(&a.id)))
            .collect();
        let own = note("Apps of the system", "Files, Photos, Settings and so on belong to ProtOS and stay. All others can be removed here.");
        return if items.is_empty() {
            vec![group("", vec![note("No apps added yet", "Apps from the Store appear here."), own])]
        } else {
            vec![group("", items), group("", vec![own])]
        };
    }
    let Some(app) = apps.into_iter().find(|a| a.id == arg) else {
        return vec![group("", vec![note("This app is no longer installed", "")])];
    };
    let p = &app.policy;
    let windows = matches!(kind(&app.id), "BottlesWine" | "UmuGame");
    let yes = |key: &str| p[key].as_bool().unwrap_or(false);
    let mut may = vec![
        item("network_enabled", "Internet", "", Control::Toggle(yes("network_enabled"))),
        item("storage_preset", "Files", "Used the next time the app starts", files_choice(p)),
        item("mic_policy", "Microphone", "", choice(&MIC_CAMERA, &p["mic_policy"])),
        item("camera_policy", "Camera", "", choice(&MIC_CAMERA, &p["camera_policy"])),
        item("background_access", "Run in the background", "", Control::Toggle(yes("background_access"))),
    ];
    may.retain(|i| has(&app.id, &i.id));
    if windows {
        may.push(item("usb_devices_enabled", "USB devices", "For programs that need a dongle or a device", Control::Toggle(yes("usb_devices_enabled"))));
    }
    let question = format!("Remove {} from this PC?", app.name);
    vec![
        group("This app may use", may),
        group("Remove", vec![
            item("uninstall-keep", "Remove the app", "Its settings and saved data stay, in case you add it again", Control::Danger { button: "Remove".into(), question: question.clone() }),
            item("uninstall-all", "Remove the app and its data", "This cannot be undone", Control::Danger { button: "Remove all".into(), question: format!("{question} Its saved data is deleted too.") }),
        ]),
    ]
}

async fn change(id: &str, key: &str, value: &Value) -> Result<String, String> {
    let app = apps().await?.into_iter().find(|a| a.id == id).ok_or("This app is no longer installed.")?;
    let mut p = app.policy;
    p[key] = match key {
        "mic_policy" | "camera_policy" => json!(MIC_CAMERA[index(value).min(2)].0),
        "storage_preset" => match FILES.get(index(value)) {
            Some((name, _)) => json!(name),
            None => return Ok(String::new()),
        },
        _ => json!(on(value)),
    };
    let ok: bool = call(SECPAK.0, SECPAK.1, "ApplyPolicyJson", &("", p.to_string().as_str())).await?;
    if ok { Ok(String::new()) } else { Err("This could not be changed.".into()) }
}

pub async fn act(arg: String, id: String, value: Value) -> Result<String, String> {
    if let Some(what) = id.strip_prefix("uninstall-") {
        let answer: String = call(SECPAK.0, SECPAK.1, "Uninstall", &(arg.as_str(), what == "keep")).await?;
        let answer: Json = serde_json::from_str(&answer).unwrap_or_default();
        return if answer["ok"] == true { Ok("Removed.".into()) } else { Err("The app could not be removed.".into()) };
    }
    change(&arg, &id, &value).await
}

// ----------------------------------------------------------------------- app permissions

const PERMISSIONS: [(&str, &str, &str); 5] = [
    ("camera_policy", "Camera", "camera-web-symbolic"),
    ("mic_policy", "Microphone", "audio-input-microphone-symbolic"),
    ("network_enabled", "Internet", "network-workgroup-symbolic"),
    ("storage_preset", "Files", "folder-symbolic"),
    ("background_access", "Run in the background", "media-playback-pause-symbolic"),
];

pub async fn permissions(arg: String) -> Vec<Group> {
    let apps = match apps().await {
        Ok(a) => a,
        Err(e) => return failed(&e),
    };
    if arg.is_empty() {
        let allowed = |key: &str| {
            let n = apps.iter().filter(|a| has(&a.id, key) && !matches!(&a.policy[key], Json::Bool(false)) && a.policy[key] != "Deny" && a.policy[key] != "NoFiles").count();
            match n {
                0 => "Nobody".to_string(),
                1 => "1 app".to_string(),
                n => format!("{n} apps"),
            }
        };
        return vec![group("", PERMISSIONS.iter().map(|(k, t, i)| item(*k, *t, "", Control::Enter(allowed(k))).icon(*i)).collect())];
    }
    let items: Vec<Item> = apps
        .iter()
        .filter(|a| has(&a.id, &arg))
        .map(|a| {
            let control = match arg.as_str() {
                "mic_policy" | "camera_policy" => choice(&MIC_CAMERA, &a.policy[&arg]),
                "storage_preset" => files_choice(&a.policy),
                _ => Control::Toggle(a.policy[&arg].as_bool().unwrap_or(false)),
            };
            item(a.id.as_str(), a.name.as_str(), "", control).icon(picture(&a.id))
        })
        .collect();
    if items.is_empty() {
        return vec![group("", vec![note("No apps added yet", "Apps from the Store appear here.")])];
    }
    vec![group("", items)]
}

pub async fn permissions_act(arg: String, id: String, value: Value) -> Result<String, String> {
    change(&id, &arg, &value).await
}

// --------------------------------------------------------------------------- background

pub async fn background(_: String) -> Vec<Group> {
    let apps = match apps().await {
        Ok(a) => a,
        Err(e) => return failed(&e),
    };
    let mut items: Vec<Item> = apps
        .iter()
        .map(|a| item(a.id.as_str(), a.name.as_str(), "", Control::Toggle(a.policy["background_access"].as_bool().unwrap_or(false))).icon(picture(&a.id)))
        .collect();
    if items.is_empty() {
        items.push(note("No apps added yet", "Apps from the Store appear here."));
    }
    vec![
        group("", vec![note("How it works", "On battery, an app you have not looked at for ten minutes is paused until you open it again. Music, calls and downloads are never paused.")]),
        group("May go on working", items),
    ]
}

pub async fn background_act(_: String, id: String, value: Value) -> Result<String, String> {
    change(&id, "background_access", &value).await?;
    let _: Result<bool, String> = call("org.ultima.Freezer", "/org/ultima/Freezer", "SetBackgroundAccess", &(id.as_str(), on(&value))).await;
    Ok(String::new())
}

// ------------------------------------------------------------------- Windows and family

pub async fn windows(_: String) -> Vec<Group> {
    let mut items: Vec<Item> = menu_entries(WINDOWS).into_iter().map(|(_, name)| item("", name, "", Control::None)).collect();
    if items.is_empty() {
        items.push(note("No Windows apps yet", "Open an .exe or .msi file in Files, or look under Windows apps in the Store."));
    }
    items.push(item("manage", "Bottles", "For programs that need another version of Windows or extra parts", Control::Button("Open".into())));
    vec![group("", items)]
}

pub async fn windows_act(_: String, _: String, _: Value) -> Result<String, String> {
    start("bottles", &[]);
    Ok(String::new())
}

pub async fn android(_: String) -> Vec<Group> {
    let mut items: Vec<Item> = menu_entries(ANDROID).into_iter().map(|(id, name)| item("", name, "", Control::None).icon(picture(&id))).collect();
    if items.is_empty() {
        items.push(note("No Android apps yet", "The Store has thousands of free ones. An .apk file in Files works, too."));
    }
    items.push(item("get", "Get Android apps", "Opens the Store", Control::Button("Open".into())));
    let limits = note("What does not work", "Google Play and apps that need it, the camera, the microphone and Bluetooth. What an app may do is under All apps.");
    vec![group("", items), group("", vec![limits])]
}

pub async fn android_act(_: String, _: String, _: Value) -> Result<String, String> {
    start("ultima-store", &["android"]);
    Ok(String::new())
}

pub async fn parental(_: String) -> Vec<Group> {
    if installed("malcontent-control") {
        vec![group("", vec![
            item("open", "Limits for a child's account", "Which apps may be opened and installed", Control::Button("Open".into())),
            note("The child needs an own account", "Create one under You and other people first, without administrator rights."),
        ])]
    } else {
        vec![group("", vec![note("Not available", "The part of the system for this is missing.")])]
    }
}

pub async fn parental_act(_: String, _: String, _: Value) -> Result<String, String> {
    start("malcontent-control", &[]);
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_rules_and_choices() {
        let p = standard_policy("bottle:Games:Notepad");
        assert_eq!((p["runtime"].as_str(), p["network_enabled"].as_bool()), (Some("BottlesWine"), Some(false)));
        let p = standard_policy("android:org.x.App");
        assert_eq!((p["runtime"].as_str(), p["network_enabled"].as_bool()), (Some("Android"), Some(false)));
        assert!(!has("android:org.x.App", "mic_policy") && has("android:org.x.App", "network_enabled") && has("org.x.App", "mic_policy"));
        let p = standard_policy("umu:1");
        assert!(matches!(files_choice(&p), Control::Choice { selected: Some(5), .. }));
        let p = standard_policy("org.x.App");
        assert!(matches!(files_choice(&p), Control::Choice { selected: Some(0), .. }));
        assert!(matches!(choice(&MIC_CAMERA, &p["mic_policy"]), Control::Choice { selected: Some(1), .. }));
    }

    #[test]
    fn list_of_apps() {
        let l = parse_list("org.mozilla.Thunderbird\tThunderbird\n\norg.x.NoName\n");
        assert_eq!(l["org.mozilla.Thunderbird"], "Thunderbird");
        assert_eq!(l["org.x.NoName"], "org.x.NoName");
    }
}
