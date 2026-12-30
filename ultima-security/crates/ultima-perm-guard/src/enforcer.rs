//! Live OS enforcement adapters for `ultima-perm-guard`:
//! - `org.freedesktop.impl.portal.PermissionStore` live updates
//! - Cutting apps off from the internet through `ultima-netguard-helper` + `flatpak override --unshare=network`

use crate::network_kill::{resolve_assistant_llama_port, BlockedCgroupScope, NetguardRequest};
use std::io::Write;
use std::process::{Command, Stdio};

const NETGUARD_HELPER: &str = "/usr/libexec/ultima/ultima-netguard-helper";

pub async fn set_portal_device_permission(
    resource: &str,
    app_id: &str,
    allow: bool,
) -> bool {
    let Ok(conn) = zbus::Connection::session().await else {
        return false;
    };
    let perms: Vec<&str> = if allow { vec!["yes"] } else { vec!["no"] };
    let res = conn
        .call_method(
            Some("org.freedesktop.impl.portal.PermissionStore"),
            "/org/freedesktop/impl/portal/PermissionStore",
            Some("org.freedesktop.impl.portal.PermissionStore"),
            "SetPermission",
            &("devices", true, resource, app_id, perms),
        )
        .await;
    res.is_ok()
}

pub fn build_flatpak_network_override_args(app_id: &str, enabled: bool) -> Vec<String> {
    vec![
        "override".into(),
        "--user".into(),
        if enabled {
            "--share=network".into()
        } else {
            "--unshare=network".into()
        },
        app_id.to_string(),
    ]
}

/// Hands the list of blocked apps to the one helper that may change the firewall.
pub fn apply_network_blocks(blocked: Vec<BlockedCgroupScope>) -> bool {
    let request = NetguardRequest { ai_port: resolve_assistant_llama_port(), blocked };
    let Ok(text) = serde_json::to_string(&request) else {
        return false;
    };
    let started = Command::new("pkexec").arg(NETGUARD_HELPER).stdin(Stdio::piped()).spawn();
    let Ok(mut helper) = started else {
        return false;
    };
    if let Some(mut input) = helper.stdin.take() {
        let _ = input.write_all(text.as_bytes());
    }
    let done = helper.wait().map(|s| s.success()).unwrap_or(false);
    if !done {
        tracing::warn!("the internet could not be switched for an app");
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_flatpak_network_override_args() {
        assert_eq!(
            build_flatpak_network_override_args("org.example.App", false),
            vec!["override", "--user", "--unshare=network", "org.example.App"]
        );
    }
}
