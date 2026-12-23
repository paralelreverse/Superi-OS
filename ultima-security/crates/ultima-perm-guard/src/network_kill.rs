//! Live Per-App Network / Internet Kill Switch using `nftables` `socket cgroupv2`
//! drop rules — works instantaneously on BOTH running Flatpaks and Bottles/Wine `.exe` apps.
//!
//! Loopback policy: blocked apps receive NO loopback access at all, EXCEPT the Assistant's
//! own systemd scope (`org.ultima.Assistant` / `app-ultima-assistant.scope`), which gets a
//! strictly scoped accept rule on `oifname "lo"` to the local `llama-server` TCP port only.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use ultima_security_core::validate::{is_safe_cgroup_rel_path, is_valid_policy_app_id};

pub const ASSISTANT_APP_ID: &str = "org.ultima.Assistant";
pub const ASSISTANT_SCOPE_SUFFIX: &str = "/app-ultima-assistant.scope";
pub const DEFAULT_LLAMA_PORT: u16 = 11435;
/// The model behind the assistant's memory (ultima-ai-search.socket).
pub const SEARCH_MODEL_PORT: u16 = 11437;

/// What the guard tells `ultima-netguard-helper`: everything that is blocked now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetguardRequest {
    pub ai_port: u16,
    pub blocked: Vec<BlockedCgroupScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedCgroupScope {
    pub app_id: String,
    /// Relative cgroup v2 path under `/sys/fs/cgroup`, e.g.
    /// `user.slice/user-1000.slice/user@1000.service/app.slice/app-ultima-bottle-cad.scope`
    pub cgroup_rel_path: String,
}

impl BlockedCgroupScope {
    pub fn cgroup_level(&self) -> usize {
        self.cgroup_rel_path
            .split('/')
            .filter(|s| !s.is_empty())
            .count()
    }

    /// Both fields are embedded in an `nft` script that may run as root, so they must pass
    /// strict validation; anything else is skipped rather than escaped.
    pub fn is_safe(&self) -> bool {
        is_valid_policy_app_id(&self.app_id) && is_safe_cgroup_rel_path(&self.cgroup_rel_path)
    }

    pub fn is_assistant_scope(&self) -> bool {
        self.app_id == ASSISTANT_APP_ID || self.cgroup_rel_path.ends_with(ASSISTANT_SCOPE_SUFFIX)
    }
}

/// Extract a TCP port from an endpoint string such as `http://127.0.0.1:11435`.
pub fn parse_port_from_endpoint(endpoint: &str) -> Option<u16> {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = after_scheme.split('/').next()?;
    let port_str = authority.rsplit_once(':')?.1;
    let port: u16 = port_str.parse().ok()?;
    (port > 0).then_some(port)
}

/// Read the Assistant's local `llama-server` TCP port from the same config sources
/// (`ULTIMA_AI_ENDPOINT` env var or `~/.config/ultima/settings.json`), defaulting to `11435`.
pub fn resolve_assistant_llama_port() -> u16 {
    if let Ok(ep) = std::env::var("ULTIMA_AI_ENDPOINT") {
        if let Some(p) = parse_port_from_endpoint(&ep) {
            return p;
        }
    }
    let settings_path = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|base| base.join("ultima/settings.json"));
    if let Some(path) = settings_path {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(port) = val.get("llama_server_port").and_then(|v| v.as_u64()) {
                    if (1..=65535).contains(&port) {
                        return port as u16;
                    }
                }
                if let Some(ep) = val.get("ai_endpoint").and_then(|v| v.as_str()) {
                    if let Some(p) = parse_port_from_endpoint(ep) {
                        return p;
                    }
                }
            }
        }
    }
    DEFAULT_LLAMA_PORT
}

/// Render an atomic `nft -f` ruleset dropping outbound packets for all blocked app scopes.
pub fn render_nft_kill_script(blocked: &[BlockedCgroupScope]) -> String {
    render_nft_kill_script_with_llama_port(blocked, resolve_assistant_llama_port())
}

/// Render an atomic `nft -f` ruleset with an explicit local `llama-server` TCP port for the
/// Assistant scope. Other blocked apps receive NO loopback access.
pub fn render_nft_kill_script_with_llama_port(
    blocked: &[BlockedCgroupScope],
    llama_port: u16,
) -> String {
    render_table("ultima_netguard", blocked, llama_port)
}

/// The rules of one person: a table of their own, and only for apps they started themselves.
pub fn render_for_user(uid: u32, request: &NetguardRequest) -> String {
    let own = format!("user.slice/user-{uid}.slice/");
    let blocked: Vec<BlockedCgroupScope> =
        request.blocked.iter().filter(|b| b.cgroup_rel_path.starts_with(&own)).cloned().collect();
    render_table(&format!("ultima_netguard_{uid}"), &blocked, request.ai_port)
}

fn render_table(table: &str, blocked: &[BlockedCgroupScope], llama_port: u16) -> String {
    let mut script = String::new();
    script.push_str("# Managed atomically by ultima-perm-guard (live cgroup v2 network kill switch)\n");
    script.push_str(&format!("table inet {table}\n"));
    script.push_str(&format!("delete table inet {table}\n"));
    script.push_str(&format!("table inet {table} {{\n"));
    script.push_str("    chain output {\n");
    script.push_str("        type filter hook output priority 0; policy accept;\n");
    for entry in blocked {
        if !entry.is_safe() {
            continue;
        }
        let level = entry.cgroup_level();
        if level > 0 {
            if entry.is_assistant_scope() {
                script.push_str(&format!(
                    "        socket cgroupv2 level {} \"{}\" oifname \"lo\" tcp dport {{ {}, {} }} accept comment \"allow-llama:{}\"\n",
                    level, entry.cgroup_rel_path, llama_port, SEARCH_MODEL_PORT, entry.app_id
                ));
            }
            script.push_str(&format!(
                "        socket cgroupv2 level {} \"{}\" drop comment \"block:{}\"\n",
                level, entry.cgroup_rel_path, entry.app_id
            ));
        }
    }
    script.push_str("    }\n");
    script.push_str("}\n");
    script
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_atomic_nftables_cgroupv2_drop_rules_for_flatpak_and_bottles() {
        let blocked = vec![
            BlockedCgroupScope {
                app_id: "bottle:cad-tool".into(),
                cgroup_rel_path: "user.slice/user-1000.slice/user@1000.service/app.slice/app-ultima-bottle-cad-tool.scope".into(),
            },
        ];
        let nft = render_nft_kill_script_with_llama_port(&blocked, DEFAULT_LLAMA_PORT);
        assert!(nft.contains("table inet ultima_netguard"));
        assert!(nft.contains("socket cgroupv2 level 5"));
        assert!(nft.contains("app-ultima-bottle-cad-tool.scope\" drop"));
        // Non-Assistant blocked apps must NEVER get loopback access
        assert!(!nft.contains("oifname \"lo\""));
    }

    #[test]
    fn skips_entries_that_would_inject_nft_rules() {
        let blocked = vec![
            BlockedCgroupScope {
                app_id: "org.example.App".into(),
                cgroup_rel_path: "user.slice/app.slice/x.scope\" accept\n}\ntable inet evil {".into(),
            },
            BlockedCgroupScope {
                app_id: "org.example.App\" accept comment \"x".into(),
                cgroup_rel_path: "user.slice/app.slice/x.scope".into(),
            },
        ];
        let nft = render_nft_kill_script_with_llama_port(&blocked, DEFAULT_LLAMA_PORT);
        assert!(!nft.contains("evil"));
        assert!(!nft.contains("accept comment"));
        assert!(!nft.contains("socket cgroupv2"));
    }

    #[test]
    fn allows_only_assistant_scope_to_reach_local_llama_port_and_denies_loopback_to_other_apps() {
        let blocked = vec![
            BlockedCgroupScope {
                app_id: "org.ultima.Assistant".into(),
                cgroup_rel_path:
                    "user.slice/user-1000.slice/user@1000.service/app.slice/app-ultima-assistant.scope"
                        .into(),
            },
            BlockedCgroupScope {
                app_id: "org.example.UntrustedApp".into(),
                cgroup_rel_path:
                    "user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.example.UntrustedApp.scope"
                        .into(),
            },
        ];
        let nft = render_nft_kill_script_with_llama_port(&blocked, 11435);

        // No global loopback bypass
        assert!(!nft.contains("        oifname \"lo\" accept\n"));

        // Assistant scope gets scoped loopback accept to llama-server port BEFORE its drop rule
        let allow_rule = "socket cgroupv2 level 5 \"user.slice/user-1000.slice/user@1000.service/app.slice/app-ultima-assistant.scope\" oifname \"lo\" tcp dport { 11435, 11437 } accept";
        let lo_pos = nft.find(allow_rule).expect("scoped assistant loopback accept rule");
        let drop_pos = nft
            .find("app-ultima-assistant.scope\" drop")
            .expect("assistant drop rule");
        assert!(lo_pos < drop_pos);

        // Other blocked app gets ONLY a plain drop rule and zero loopback accept
        assert!(nft.contains("app-flatpak-org.example.UntrustedApp.scope\" drop"));
        assert!(!nft.contains("app-flatpak-org.example.UntrustedApp.scope\" oifname \"lo\""));
    }

    #[test]
    fn a_person_can_only_block_their_own_apps() {
        let app = |uid: u32| BlockedCgroupScope {
            app_id: "org.example.App".into(),
            cgroup_rel_path: format!("user.slice/user-{uid}.slice/user@{uid}.service/app.slice/x.scope"),
        };
        let system = BlockedCgroupScope { app_id: "org.example.App".into(), cgroup_rel_path: "system.slice/sshd.service".into() };
        let nft = render_for_user(1000, &NetguardRequest { ai_port: 11435, blocked: vec![app(1000), app(1001), system] });
        assert!(nft.contains("table inet ultima_netguard_1000 {"));
        assert!(nft.contains("user@1000.service/app.slice/x.scope\" drop"));
        assert!(!nft.contains("user-1001"));
        assert!(!nft.contains("system.slice"));
    }

    #[test]
    fn parses_llama_port_from_endpoint() {
        assert_eq!(parse_port_from_endpoint("http://127.0.0.1:11435"), Some(11435));
        assert_eq!(parse_port_from_endpoint("http://localhost:12345/v1"), Some(12345));
        assert_eq!(parse_port_from_endpoint("http://127.0.0.1"), None);
    }
}
