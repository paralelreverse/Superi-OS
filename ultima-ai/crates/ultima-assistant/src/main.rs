//! Entry point for `org.ultima.Assistant` (Ultima Assistant GUI + session D-Bus
//! listener for `OpenWithPrompt` handoffs from the Start Menu and Ultima Files).
//!
//! Runs inside its own systemd user scope (`app-ultima-assistant.scope`) so
//! `ultima-perm-guard`'s per-app `nftables` cgroup v2 network kill switch applies
//! to Ultima Assistant cleanly (while keeping `127.0.0.1` loopback for `llama-server`).

mod app;
mod conversation;

use app::{enqueue_external_prompt, UltimaAssistantApp};
use std::fs;
use std::process::Command;
use ultima_ai_harness::mcp_tools::{
    assistant_cgroup_rel_path_for_uid, default_settings_path, is_assistant_online_enabled,
    ASSISTANT_SCOPE_UNIT,
};
use zbus::{interface, ConnectionBuilder};

struct AssistantDbusService;

#[interface(name = "org.ultima.Assistant")]
impl AssistantDbusService {
    fn open_with_prompt(&self, prompt: &str) {
        enqueue_external_prompt(prompt.to_string());
    }
}

fn current_uid_best_effort() -> u32 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u32>().ok())
        })
        .unwrap_or(1000)
}

/// If launched directly outside `app-ultima-assistant.scope`, re-exec inside the scope
/// when `systemd-run --user` is available.
fn maybe_enter_systemd_scope() {
    if std::env::var_os("ULTIMA_ASSISTANT_SCOPED").is_some() {
        return;
    }
    let Ok(cgroup) = fs::read_to_string("/proc/self/cgroup") else {
        return;
    };
    if cgroup.contains(ASSISTANT_SCOPE_UNIT) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cmd = Command::new("systemd-run");
    cmd.args([
        "--user",
        "--scope",
        "--collect",
        &format!("--unit={ASSISTANT_SCOPE_UNIT}"),
        "--setenv=ULTIMA_ASSISTANT_SCOPED=1",
    ])
    .arg(&exe)
    .args(&args);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = cmd.exec();
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

fn spawn_dbus_listener() {
    std::thread::spawn(|| {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            if let Ok(conn) = ConnectionBuilder::session()
                .and_then(|b| b.name("org.ultima.Assistant"))
                .and_then(|b| b.serve_at("/org/ultima/Assistant", AssistantDbusService))
                .expect("assistant dbus builder")
                .build()
                .await
            {
                let online = default_settings_path()
                    .map(|p| is_assistant_online_enabled(&p))
                    .unwrap_or(false);
                let scope_path = assistant_cgroup_rel_path_for_uid(current_uid_best_effort());
                let _ = conn
                    .call_method(
                        Some("org.ultima.PermGuard"),
                        "/org/ultima/PermGuard",
                        Some("org.ultima.PermGuard"),
                        "SetNetworkEnabled",
                        &("org.ultima.Assistant", scope_path.as_str(), online),
                    )
                    .await;
                tracing::info!(
                    online,
                    scope = ASSISTANT_SCOPE_UNIT,
                    "ultima-assistant listening on org.ultima.Assistant"
                );
                std::future::pending::<()>().await;
            }
        });
    });
}

fn main() -> cosmic::iced::Result {
    maybe_enter_systemd_scope();

    tracing_subscriber::fmt()
        .with_env_filter("ultima_assistant=info")
        .init();

    spawn_dbus_listener();
    let initial_prompt = std::env::args().nth(1);
    cosmic::app::run::<UltimaAssistantApp>(
        cosmic::app::Settings::default().size(cosmic::iced::Size::new(1000.0, 660.0)),
        initial_prompt,
    )?;
    end_now()
}

/// Ends the app at once. The usual way first takes the window's libraries apart while threads that listen to the
/// window, the clipboard or sound still run, and one of them can crash then.
pub(crate) fn end_now() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    unsafe { _exit(0) }
}
