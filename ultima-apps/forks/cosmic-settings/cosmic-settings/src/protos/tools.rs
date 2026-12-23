//! Small helpers for the pages: run a program with a time limit, call a service, read a setting.

use super::{Item, Value};
use std::path::PathBuf;
use std::time::Duration;
pub use ultima_devices::run::start;

const PATIENCE: Duration = Duration::from_secs(5);
/// Does the few things that need the administrator. Asks for the password itself.
const HELPER: &str = "/usr/libexec/ultima/ultima-settings-helper";

pub async fn out(program: &str, args: &[&str]) -> Option<String> {
    ultima_devices::run::output(program, args, PATIENCE).await
}

pub async fn out_within(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    ultima_devices::run::output(program, args, limit).await
}

/// Runs something to its end; `Err` holds what it said.
pub async fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let result = tokio::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).output().await;
    match result {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()),
        Ok(o) => {
            let said = String::from_utf8_lossy(&o.stderr).trim().to_string();
            tracing::warn!("{program} {args:?}: {said}");
            Err(if o.status.code() == Some(126) || o.status.code() == Some(127) && program == "pkexec" {
                "Nothing was changed: the password was not entered.".to_string()
            } else {
                said.lines().last().unwrap_or("It did not work.").trim_start_matches("Error: ").to_string()
            })
        }
        Err(e) => {
            tracing::warn!("{program}: {e}");
            Err("A part of the system needed for this is missing.".to_string())
        }
    }
}

pub async fn helper(args: &[&str]) -> Result<String, String> {
    let mut all = vec![HELPER];
    all.extend(args);
    run("pkexec", &all).await
}

pub fn installed(program: &str) -> bool {
    which::which(program).is_ok()
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn on(v: &Value) -> bool {
    matches!(v, Value::On(true))
}

pub fn index(v: &Value) -> usize {
    if let Value::Index(n) = v { *n } else { 0 }
}

pub fn typed(v: Value) -> String {
    if let Value::Text(t) = v { t.trim().to_string() } else { String::new() }
}

pub fn number(v: &Value) -> f32 {
    if let Value::Number(n) = v { *n } else { 0.0 }
}

pub fn note(title: &str, detail: &str) -> Item {
    super::item("", title, detail, super::Control::None)
}

pub fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    match bytes {
        0 => "nothing".into(),
        _ if gb >= 100.0 => format!("{gb:.0} GB"),
        _ if gb >= 1.0 => format!("{gb:.1} GB"),
        _ if bytes >= 1_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => "less than 1 MB".into(),
    }
}

/// `~/.config/ultima/settings.json`, shared with the Start menu, the assistant and the search.
pub mod shared {
    use serde_json::{Value, json};
    use std::path::PathBuf;

    pub fn path() -> PathBuf {
        dirs::config_dir().unwrap_or_default().join("ultima/settings.json")
    }

    pub fn read() -> Value {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    pub fn flag(key: &str, otherwise: bool) -> bool {
        read().get(key).and_then(Value::as_bool).unwrap_or(otherwise)
    }

    pub fn text(key: &str) -> String {
        read().get(key).and_then(Value::as_str).unwrap_or_default().to_string()
    }

    /// Keeps everything else in the file.
    pub fn write(key: &str, value: Value) -> Result<String, String> {
        let mut all = read();
        all[key] = value;
        save(&path(), &all)
    }

    pub fn save(path: &std::path::Path, value: &Value) -> Result<String, String> {
        let new = path.with_extension("new");
        std::fs::create_dir_all(path.parent().unwrap_or(path))
            .and_then(|()| std::fs::write(&new, serde_json::to_string_pretty(value).unwrap_or_default()))
            .and_then(|()| std::fs::rename(&new, path))
            .map(|()| String::new())
            .map_err(|e| format!("The setting could not be saved: {e}"))
    }
}

/// Calls a method of one of our services and gives back its answer.
pub async fn call<B, R>(service: &str, path: &str, method: &str, body: &B) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType + Sync,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let work = async {
        let bus = zbus::Connection::session().await?;
        let reply = bus.call_method(Some(service), path, Some(service), method, body).await?;
        let body = reply.body();
        body.deserialize::<R>()
    };
    match tokio::time::timeout(Duration::from_secs(20), work).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => {
            tracing::warn!("{service} {method}: {e}");
            Err("The service for this is not running.".to_string())
        }
        Err(_) => Err("The service for this did not answer.".to_string()),
    }
}
