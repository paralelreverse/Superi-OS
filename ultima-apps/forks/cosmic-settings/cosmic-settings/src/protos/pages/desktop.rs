use crate::protos::tools::*;
use crate::protos::{Control, Group, Value, group, item};
use serde_json::{Value as Json, json};

const HUB: (&str, &str) = ("org.ultima.Hub", "/org/ultima/Hub");

pub async fn hub(_: String) -> Vec<Group> {
    let quiet: Result<bool, String> = call(HUB.0, HUB.1, "GetDnd", &()).await;
    match quiet {
        Ok(quiet) => vec![group("", vec![
            item("dnd", "Do not disturb", "Notifications wait in The Hub without a pop-up or a sound", Control::Toggle(quiet)),
            item("clear", "Older notifications", "", Control::Button("Clear".into())),
        ])],
        Err(e) => vec![group("", vec![note("Notifications", &e)])],
    }
}

pub async fn hub_act(_: String, id: String, value: Value) -> Result<String, String> {
    if id == "dnd" {
        call::<_, bool>(HUB.0, HUB.1, "SetDnd", &(on(&value),)).await.map(|_| String::new())
    } else {
        let n: u32 = call(HUB.0, HUB.1, "ClearEarlier", &()).await?;
        Ok(if n == 0 { "There were none.".into() } else { format!("{n} cleared.") })
    }
}

fn pinned() -> Vec<String> {
    let all = shared::read();
    all.get("pinned_apps")
        .and_then(Json::as_array)
        .map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

pub async fn start_menu(_: String) -> Vec<Group> {
    let plain = shared::flag("clear_wall_start_menu", false);
    let mut groups = vec![group("", vec![item("search", "Search field", "Off: only the apps, power and lock", Control::Toggle(!plain))])];
    let names = super::apps::names().await;
    let pins: Vec<_> = pinned()
        .into_iter()
        .map(|id| {
            let name = names.get(&id).cloned().unwrap_or_else(|| id.clone());
            item(format!("unpin {id}"), name, "", Control::Button("Unpin".into()))
        })
        .collect();
    groups.push(if pins.is_empty() {
        group("Pinned apps", vec![note("None yet", "Right-click an app in the Start menu and choose Pin. Pinned apps come first.")])
    } else {
        group("Pinned apps", pins)
    });
    groups
}

pub async fn start_menu_act(_: String, id: String, value: Value) -> Result<String, String> {
    if id == "search" {
        return shared::write("clear_wall_start_menu", json!(!on(&value)));
    }
    let app = id.trim_start_matches("unpin ");
    let left: Vec<String> = pinned().into_iter().filter(|p| p != app).collect();
    shared::write("pinned_apps", json!(left))
}

// ------------------------------------------------------------------------- theme packs

const PACKS: (&str, &str, &str) =
    ("org.ultima.SettingsExtension.Phase6", "/org/ultima/SettingsExtension/StructuralThemes", "org.ultima.SettingsExtension");

/// The older settings services share one interface name, so they need a call of their own.
pub async fn ask_service(service: &str, path: &str, method: &str, text: Option<&str>) -> Result<String, String> {
    let work = async {
        let bus = zbus::Connection::session().await?;
        let reply = match text {
            Some(t) => bus.call_method(Some(service), path, Some(PACKS.2), method, &(t,)).await?,
            None => bus.call_method(Some(service), path, Some(PACKS.2), method, &()).await?,
        };
        let body = reply.body();
        body.deserialize::<String>()
    };
    match tokio::time::timeout(std::time::Duration::from_secs(60), work).await {
        Ok(Ok(t)) => Ok(t),
        _ => Err("The service for this did not answer.".into()),
    }
}

/// "aero-glass" -> "Aero glass"
fn words(id: &str) -> String {
    let t = id.replace('-', " ").replace("ultima", "ProtOS").replace("protos", "ProtOS");
    let mut c = t.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

fn options(schema: &Json, widget: &str) -> (Vec<String>, usize) {
    let all = schema["sections"].as_array().into_iter().flatten().flat_map(|s| s["widgets"].as_array().into_iter().flatten());
    for w in all {
        let d = &w["Dropdown"];
        if d["id"] == widget {
            let options: Vec<String> = d["options"].as_array().into_iter().flatten().filter_map(Json::as_str).map(str::to_string).collect();
            let at = options.iter().position(|o| d["selected"] == **o).unwrap_or(0);
            return (options, at);
        }
    }
    (Vec::new(), 0)
}

pub async fn theme_packs(_: String) -> Vec<Group> {
    let schema = match ask_service(PACKS.0, PACKS.1, "GetPageSchema", None).await {
        Ok(t) => serde_json::from_str::<Json>(&t).unwrap_or_default(),
        Err(e) => return vec![group("", vec![note("Theme packs", &e)])],
    };
    let (packs, at) = options(&schema, "theme_pack");
    vec![group("", vec![
        item("pack", "Look", "Changes colours, corners and the panel together", Control::Choice {
            options: packs.iter().map(|p| words(p)).collect(),
            selected: Some(at),
        }),
        item("default", "ProtOS standard", "", Control::Button("Restore".into())),
    ])]
}

pub async fn theme_packs_act(_: String, id: String, value: Value) -> Result<String, String> {
    if id == "default" {
        return ask_service(PACKS.0, PACKS.1, "TriggerAction", Some("restore_default")).await.map(|_| "Done.".into());
    }
    let schema = ask_service(PACKS.0, PACKS.1, "GetPageSchema", None).await?;
    let (packs, _) = options(&serde_json::from_str(&schema).unwrap_or_default(), "theme_pack");
    let pack = packs.get(index(&value)).ok_or("This look is no longer there.")?;
    ask_service(PACKS.0, PACKS.1, "TriggerAction", Some(&format!("__set_widget__:theme_pack:{pack}"))).await?;
    ask_service(PACKS.0, PACKS.1, "TriggerAction", Some("apply_pack")).await.map(|_| "Done.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_choices_of_a_service() {
        let s = json!({"sections":[{"title":"x","widgets":[{"ActionButton":{"id":"a","label":"b"}},
            {"Dropdown":{"id":"theme_pack","label":"","options":["ultima-default","aero-glass"],"selected":"aero-glass"}}]}]});
        assert_eq!(options(&s, "theme_pack"), (vec!["ultima-default".to_string(), "aero-glass".to_string()], 1));
        assert_eq!(words("ultima-default"), "ProtOS default");
        assert_eq!(words("aero-glass"), "Aero glass");
    }
}
