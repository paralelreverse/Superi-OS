//! 8 GB RAM, opt-in flag, loopback endpoint, and local VLM grounding readiness probes.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

/// 8 GB laptop floor accounting for firmware/iGPU reserved RAM.
pub const MIN_RAM_TOTAL_MIB: u64 = 7168;
pub const MIN_RAM_AVAILABLE_MIB: u64 = 1536;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseSettings {
    pub ai_master_enabled: bool,
    pub computer_use_enabled: bool,
    pub require_step_confirmation: bool,
    pub max_steps: u32,
    pub min_confidence: f32,
    pub endpoint_url: String,
}

impl Default for ComputerUseSettings {
    fn default() -> Self {
        Self {
            ai_master_enabled: true,
            computer_use_enabled: false,
            require_step_confirmation: true,
            max_steps: 12,
            min_confidence: 0.65,
            endpoint_url: "http://127.0.0.1:8080".into(),
        }
    }
}

pub fn settings_json_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/settings.json")
}

pub fn load_settings() -> ComputerUseSettings {
    let mut cfg = ComputerUseSettings::default();
    let Ok(raw) = fs::read_to_string(settings_json_path()) else {
        return cfg;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return cfg;
    };
    if let Some(v) = val.get("ai_master_enabled").and_then(|v| v.as_bool()) {
        cfg.ai_master_enabled = v;
    }
    if let Some(v) = val.get("computer_use_enabled").and_then(|v| v.as_bool()) {
        cfg.computer_use_enabled = v;
    }
    if let Some(v) = val
        .get("computer_use_require_confirmation")
        .and_then(|v| v.as_bool())
    {
        cfg.require_step_confirmation = v;
    }
    if let Some(v) = val.get("computer_use_max_steps").and_then(|v| v.as_u64()) {
        cfg.max_steps = (v as u32).clamp(1, 30);
    }
    if let Some(v) = val
        .get("computer_use_endpoint_url")
        .and_then(|v| v.as_str())
    {
        cfg.endpoint_url = v.trim().trim_end_matches('/').to_string();
    }
    cfg
}

/// Parses Linux `/proc/meminfo` returning `(MemTotal_MiB, MemAvailable_MiB)`.
pub fn parse_proc_meminfo(raw: &str) -> (u64, u64) {
    let mut total_kib = 0u64;
    let mut avail_kib = 0u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kib = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kib = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }
    (total_kib / 1024, avail_kib / 1024)
}

/// Strictly permits only local loopback HTTP endpoints so screenshots never leave the PC.
pub fn is_loopback_endpoint(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or("");
    if let Some(inner) = host_port.strip_prefix('[') {
        return inner.starts_with("::1]");
    }
    let host = host_port.split(':').next().unwrap_or("");
    host == "127.0.0.1" || host == "localhost"
}

/// Checks whether a model identifier served by `llama-server` supports vision grounding.
pub fn is_vision_grounding_model(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    lower.contains("lfm3-vl")
        || lower.contains("-vl")
        || lower.contains("vision")
        || lower.contains("ui-tars")
        || lower.contains("os-atlas")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessReport {
    pub ready: bool,
    pub ai_master_enabled: bool,
    pub computer_use_enabled: bool,
    pub mem_total_mib: u64,
    pub mem_available_mib: u64,
    pub loopback_verified: bool,
    pub active_vlm_model: Option<String>,
    pub blockers: Vec<String>,
}

pub fn evaluate_readiness(
    settings: &ComputerUseSettings,
    mem_total_mib: u64,
    mem_available_mib: u64,
    active_vlm_model: Option<String>,
) -> ReadinessReport {
    let mut blockers = Vec::new();
    let loopback_verified = is_loopback_endpoint(&settings.endpoint_url);

    if !settings.ai_master_enabled {
        blockers.push("Local AI master switch is OFF.".into());
    }
    if !settings.computer_use_enabled {
        blockers.push("Opt-in Visual Computer Use toggle is OFF (default).".into());
    }
    if !loopback_verified {
        blockers.push(format!(
            "Endpoint `{}` is not local loopback (127.0.0.1/localhost/[::1]).",
            settings.endpoint_url
        ));
    }
    if mem_total_mib < MIN_RAM_TOTAL_MIB {
        blockers.push(format!(
            "Total RAM {mem_total_mib} MiB is below the 8 GB floor ({MIN_RAM_TOTAL_MIB} MiB)."
        ));
    }
    if mem_available_mib < MIN_RAM_AVAILABLE_MIB {
        blockers.push(format!(
            "Available RAM {mem_available_mib} MiB is below {MIN_RAM_AVAILABLE_MIB} MiB required for VLM grounding."
        ));
    }
    match &active_vlm_model {
        Some(m) if is_vision_grounding_model(m) => {}
        Some(m) => blockers.push(format!(
            "Active local model `{m}` is not a vision-language GUI grounding model."
        )),
        None => blockers.push("No local vision-language model server detected on loopback.".into()),
    }

    ReadinessReport {
        ready: blockers.is_empty(),
        ai_master_enabled: settings.ai_master_enabled,
        computer_use_enabled: settings.computer_use_enabled,
        mem_total_mib,
        mem_available_mib,
        loopback_verified,
        active_vlm_model,
        blockers,
    }
}

pub async fn probe_readiness(settings: &ComputerUseSettings) -> ReadinessReport {
    let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let (total_mib, avail_mib) = parse_proc_meminfo(&meminfo);

    let mut active_model = None;
    if is_loopback_endpoint(&settings.endpoint_url) {
        if let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_millis(750))
            .build()
        {
            let url = format!("{}/v1/models", settings.endpoint_url.trim_end_matches('/'));
            if let Ok(resp) = client.get(&url).send().await {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    active_model = val
                        .get("data")
                        .and_then(|d| d.as_array())
                        .and_then(|a| a.first())
                        .and_then(|m| m.get("id"))
                        .and_then(|id| id.as_str())
                        .map(str::to_string);
                }
            }
        }
    }

    evaluate_readiness(settings, total_mib, avail_mib, active_model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_and_enforces_loopback_and_ram_gates() {
        let mem = "MemTotal:        8192000 kB\nMemFree:         2048000 kB\nMemAvailable:    3145728 kB\n";
        let (total, avail) = parse_proc_meminfo(mem);
        assert_eq!(total, 8000);
        assert_eq!(avail, 3072);

        assert!(is_loopback_endpoint("http://127.0.0.1:8080"));
        assert!(is_loopback_endpoint("http://localhost:8080/v1"));
        assert!(is_loopback_endpoint("http://[::1]:8080"));
        assert!(!is_loopback_endpoint("https://api.openai.com/v1"));
        assert!(!is_loopback_endpoint("http://192.168.1.25:8080"));

        let mut cfg = ComputerUseSettings::default();
        // Default OFF must block readiness
        let r_off = evaluate_readiness(&cfg, total, avail, Some("LFM3-VL-2B".into()));
        assert!(!r_off.ready);

        cfg.computer_use_enabled = true;
        let r_ok = evaluate_readiness(&cfg, total, avail, Some("LFM3-VL-2B".into()));
        assert!(r_ok.ready);
        assert!(r_ok.blockers.is_empty());

        let r_low = evaluate_readiness(&cfg, 4096, 1024, Some("LFM3-VL-2B".into()));
        assert!(!r_low.ready);
        assert!(r_low.blockers.len() >= 2);
    }
}
