//! Live Per-App Network / Internet Kill Switch using `nftables` `socket cgroupv2`
//! drop rules — works instantaneously on BOTH running Flatpaks and Bottles/Wine `.exe` apps.

use ultima_security_core::validate::{is_safe_cgroup_rel_path, is_valid_policy_app_id};

#[derive(Debug, Clone, PartialEq, Eq)]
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
}

/// Render an atomic `nft -f` ruleset dropping outbound packets for all blocked app scopes.
pub fn render_nft_kill_script(blocked: &[BlockedCgroupScope]) -> String {
    let mut script = String::new();
    script.push_str("# Managed atomically by ultima-perm-guard (live cgroup v2 network kill switch)\n");
    script.push_str("table inet ultima_netguard\n");
    script.push_str("delete table inet ultima_netguard\n");
    script.push_str("table inet ultima_netguard {\n");
    script.push_str("    chain output {\n");
    script.push_str("        type filter hook output priority 0; policy accept;\n");
    script.push_str("        oifname \"lo\" accept\n");
    for entry in blocked {
        if !entry.is_safe() {
            continue;
        }
        let level = entry.cgroup_level();
        if level > 0 {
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
        let nft = render_nft_kill_script(&blocked);
        assert!(nft.contains("table inet ultima_netguard"));
        assert!(nft.contains("socket cgroupv2 level 5"));
        assert!(nft.contains("app-ultima-bottle-cad-tool.scope\" drop"));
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
        let nft = render_nft_kill_script(&blocked);
        assert!(!nft.contains("evil"));
        assert!(!nft.contains("accept comment"));
        assert!(!nft.contains("socket cgroupv2"));
    }

    #[test]
    fn keeps_loopback_allowed_when_assistant_scope_is_offline() {
        let blocked = vec![BlockedCgroupScope {
            app_id: "org.ultima.Assistant".into(),
            cgroup_rel_path:
                "user.slice/user-1000.slice/user@1000.service/app.slice/app-ultima-assistant.scope"
                    .into(),
        }];
        let nft = render_nft_kill_script(&blocked);
        let lo_pos = nft.find("oifname \"lo\" accept").expect("loopback accept rule");
        let drop_pos = nft
            .find("app-ultima-assistant.scope\" drop")
            .expect("assistant drop rule");
        assert!(lo_pos < drop_pos);
    }
}
