//! `ultima-bootnext-helper` — polkit-gated root system service for one-shot
//! `efibootmgr --bootnext <Windows Boot Manager ID>`.
//!
//! Security rules:
//! - Only accepts callers authorized by polkit for `org.ultima.bootnext-helper.set-windows`.
//! - Never accepts an arbitrary boot ID from callers; runs `efibootmgr -v` itself and
//!   sets `--bootnext` strictly to the verified Windows Boot Manager entry.
//! - Never modifies permanent `BootOrder`, so Ultima OS remains the default.

use std::collections::HashMap;
use std::process::Command;

use serde::{Deserialize, Serialize};
use ultima_winmigrate::dualboot::{plan_reboot_to_windows, query_live_efi_state};
use zbus::zvariant::{Type, Value};
use zbus::{interface, ConnectionBuilder};

pub const POLKIT_ACTION_SET_WINDOWS_BOOTNEXT: &str = "org.ultima.bootnext-helper.set-windows";
const POLKIT_ALLOW_USER_INTERACTION: u32 = 0x1;

#[derive(Debug, Serialize, Type)]
struct PolkitSubject<'a> {
    kind: &'a str,
    details: HashMap<&'a str, Value<'a>>,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize, Type)]
struct PolkitAuthorizationResult {
    is_authorized: bool,
    is_challenge: bool,
    details: HashMap<String, String>,
}

#[zbus::proxy(
    interface = "org.freedesktop.PolicyKit1.Authority",
    default_service = "org.freedesktop.PolicyKit1",
    default_path = "/org/freedesktop/PolicyKit1/Authority",
    gen_blocking = false
)]
trait PolkitAuthority {
    fn check_authorization(
        &self,
        subject: &PolkitSubject<'_>,
        action_id: &str,
        details: &HashMap<&str, &str>,
        flags: u32,
        cancellation_id: &str,
    ) -> zbus::Result<PolkitAuthorizationResult>;
}

pub fn is_valid_boot_id(id: &str) -> bool {
    id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn authorize_caller(connection: &zbus::Connection, sender: &str) -> zbus::fdo::Result<()> {
    let authority = PolkitAuthorityProxy::new(connection)
        .await
        .map_err(|e| zbus::fdo::Error::Failed(format!("polkit unavailable: {e}")))?;
    let subject = PolkitSubject {
        kind: "system-bus-name",
        details: HashMap::from([("name", Value::from(sender))]),
    };
    let result = authority
        .check_authorization(
            &subject,
            POLKIT_ACTION_SET_WINDOWS_BOOTNEXT,
            &HashMap::new(),
            POLKIT_ALLOW_USER_INTERACTION,
            "",
        )
        .await
        .map_err(|e| zbus::fdo::Error::Failed(format!("polkit check failed: {e}")))?;
    if result.is_authorized {
        Ok(())
    } else {
        Err(zbus::fdo::Error::AccessDenied(format!(
            "polkit did not authorize {POLKIT_ACTION_SET_WINDOWS_BOOTNEXT}"
        )))
    }
}

struct BootNextHelperService;

#[interface(name = "org.ultima.BootNextHelper")]
impl BootNextHelperService {
    async fn set_windows_boot_next(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        let sender = hdr
            .sender()
            .map(|s| s.to_string())
            .ok_or_else(|| zbus::fdo::Error::AccessDenied("missing D-Bus sender".into()))?;
        authorize_caller(conn, &sender).await?;

        let state = query_live_efi_state()
            .map_err(|e| zbus::fdo::Error::Failed(format!("efibootmgr -v failed: {e}")))?;
        let plan = plan_reboot_to_windows(&state)
            .map_err(|e| zbus::fdo::Error::Failed(format!("{e}")))?;
        if !is_valid_boot_id(&plan.target_entry_id) {
            return Err(zbus::fdo::Error::Failed("invalid Windows EFI boot entry id".into()));
        }

        let out = Command::new("efibootmgr")
            .args(["--bootnext", &plan.target_entry_id])
            .output()
            .map_err(|e| zbus::fdo::Error::Failed(format!("failed to invoke efibootmgr: {e}")))?;
        if !out.status.success() {
            return Err(zbus::fdo::Error::Failed(format!(
                "efibootmgr --bootnext {} failed: {}",
                plan.target_entry_id,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }

        Ok(format!(
            "Scheduled one-shot boot into {} (BootNext {}). Ultima OS remains default.",
            plan.target_label, plan.target_entry_id
        ))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_bootnext_helper=info")
        .init();

    let _conn = ConnectionBuilder::system()?
        .name("org.ultima.BootNextHelper")?
        .serve_at("/org/ultima/BootNextHelper", BootNextHelperService)?
        .build()
        .await?;

    tracing::info!("ultima-bootnext-helper listening on org.ultima.BootNextHelper");
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_4_hex_digit_boot_ids() {
        assert!(is_valid_boot_id("0001"));
        assert!(is_valid_boot_id("0A1F"));
        assert!(!is_valid_boot_id("001"));
        assert!(!is_valid_boot_id("0001;reboot"));
    }
}
