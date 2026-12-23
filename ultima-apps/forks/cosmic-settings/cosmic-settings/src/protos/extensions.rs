//! Extensions add pages for special devices. They are added in the Store and removed in the Store, with a
//! right-click in the sidebar, or on their own page. Which ones a person has is kept in
//! `~/.config/ultima/extensions.json`; the Store reads and writes the same file.

use super::tools::shared;
use serde_json::{Value, json};
use std::path::PathBuf;

/// Pages of `pages::devices`, in the order of the sidebar.
pub const ALL: [&str; 4] = ["ext-earbuds", "ext-keyboards", "ext-mice", "ext-vr"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    TurnOff,
    TurnOn,
    Store,
    Remove,
}

pub fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("ultima/extensions.json")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub installed: Vec<&'static str>,
    pub off: Vec<&'static str>,
}

impl State {
    pub fn read() -> Self {
        let v = std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
        Self::from_json(&v)
    }

    fn from_json(v: &Value) -> Self {
        let list = |key: &str| {
            let names: Vec<&str> = v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            ALL.into_iter().filter(|id| names.contains(id)).collect()
        };
        Self { installed: list("installed"), off: list("off") }
    }

    pub fn save(&self) {
        // "offered" in the same file belongs to the corner panel.
        let old = std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let mut all = old.filter(Value::is_object).unwrap_or_else(|| json!({}));
        all["installed"] = json!(self.installed);
        all["off"] = json!(self.off);
        let _ = shared::save(&path(), &all);
    }

    pub fn has(&self, id: &str) -> bool {
        self.installed.contains(&id)
    }

    pub fn is_off(&self, id: &str) -> bool {
        self.off.contains(&id)
    }

    pub fn add(&mut self, id: &'static str) {
        if !self.has(id) {
            self.installed.push(id);
            self.installed.sort_by_key(|i| ALL.iter().position(|a| a == i));
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.installed.retain(|i| *i != id);
        self.off.retain(|i| *i != id);
    }

    pub fn set_off(&mut self, id: &'static str, off: bool) {
        self.off.retain(|i| *i != id);
        if off {
            self.off.push(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_names_are_ignored_and_the_order_stays() {
        let mut s = State::from_json(&json!({"installed": ["ext-vr", "nonsense", "ext-earbuds"], "off": ["ext-vr"]}));
        assert_eq!(s.installed, ["ext-earbuds", "ext-vr"]);
        assert!(s.is_off("ext-vr"));
        s.add("ext-keyboards");
        s.add("ext-keyboards");
        assert_eq!(s.installed, ["ext-earbuds", "ext-keyboards", "ext-vr"]);
        s.remove("ext-vr");
        assert!(!s.has("ext-vr") && !s.is_off("ext-vr"));
    }
}
