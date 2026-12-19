//! Live Per-App Network / Internet Kill Switch using `nftables` `socket cgroupv2`
//! drop rules — works instantaneously on BOTH running Flatpaks and Bottles/Wine `.exe` apps.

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
    for entry in blocked {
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
}
