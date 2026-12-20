//! Deterministic hardware backend selector for `llama.cpp` (`LFM3-VL`).
//! Probes `/sys/class/drm` PCI vendor/drivers and `/proc/cpuinfo`:
//! - NVIDIA (>= 4 GiB VRAM) -> CUDA (`-ngl 99 -fa on`)
//! - AMD (`amdgpu`) -> Vulkan `coopmat2` (`-fa on`)
//! - Intel Arc / Xe (`xe` driver) -> Vulkan (Mesa ANV/Xe)
//! - Non-Xe Intel (`i915` Gen9-11 / UHD 620-630) & CPU-only -> FORCED CPU-only (`-ngl 0`)
//!   pinned to physical cores with AVX2/AVX-512.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

pub const MIN_NVIDIA_VRAM_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CpuSimd {
    Avx512,
    Avx2,
    Scalar,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuDeviceInfo {
    pub vendor_hex: String,
    pub driver: String,
    pub vram_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuInfo {
    pub physical_cores: usize,
    pub simd: CpuSimd,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InferenceBackend {
    Cuda { ngl: u32, flash_attn: bool },
    VulkanAmd { coopmat2: bool, flash_attn: bool },
    VulkanIntelXe,
    CpuOnly { ngl: u32, threads: usize, simd: CpuSimd },
}

impl InferenceBackend {
    /// Convert selected backend into exact `llama-server` CLI arguments.
    pub fn llama_server_args(&self) -> Vec<String> {
        match self {
            Self::Cuda { ngl, flash_attn } => {
                let mut args = vec!["-ngl".into(), ngl.to_string()];
                if *flash_attn {
                    args.extend(["-fa".into(), "on".into()]);
                }
                args
            }
            Self::VulkanAmd { flash_attn, .. } => {
                let mut args = vec!["-ngl".into(), "99".into()];
                if *flash_attn {
                    args.extend(["-fa".into(), "on".into()]);
                }
                args
            }
            Self::VulkanIntelXe => vec!["-ngl".into(), "99".into()],
            Self::CpuOnly { ngl, threads, .. } => vec![
                "-ngl".into(),
                ngl.to_string(),
                "-t".into(),
                (*threads).max(1).to_string(),
            ],
        }
    }

    pub fn env_overrides(&self) -> Vec<(&'static str, &'static str)> {
        match self {
            Self::VulkanAmd { coopmat2: true, .. } => {
                vec![("GGML_VK_FORCE_MAX_ALLOCATION_SIZE", "4294967296")]
            }
            Self::CpuOnly { .. } => vec![("GGML_VK_VISIBLE_DEVICES", "")],
            _ => Vec::new(),
        }
    }
}

/// Deterministic selection policy across all detected GPUs + CPU capabilities.
pub fn select_backend(gpus: &[GpuDeviceInfo], cpu: &CpuInfo) -> InferenceBackend {
    // 1. NVIDIA GPU with >= 4 GiB VRAM -> CUDA
    if gpus
        .iter()
        .any(|g| g.driver == "nvidia" && g.vram_bytes >= MIN_NVIDIA_VRAM_BYTES)
    {
        return InferenceBackend::Cuda {
            ngl: 99,
            flash_attn: true,
        };
    }

    // 2. AMD GPU (`amdgpu`) -> Vulkan coopmat2
    if gpus.iter().any(|g| g.driver == "amdgpu") {
        return InferenceBackend::VulkanAmd {
            coopmat2: true,
            flash_attn: true,
        };
    }

    // 3. Intel Arc / Xe (`xe` kernel driver) -> Vulkan
    if gpus.iter().any(|g| g.driver == "xe") {
        return InferenceBackend::VulkanIntelXe;
    }

    // 4. Non-Xe Intel (`i915` UHD 620-630) & CPU-Only -> Forced CPU-only (-ngl 0)
    InferenceBackend::CpuOnly {
        ngl: 0,
        threads: cpu.physical_cores.max(1),
        simd: cpu.simd,
    }
}

pub fn parse_cpuinfo(content: &str) -> CpuInfo {
    let mut simd = CpuSimd::Scalar;
    let mut physical_cores = 0usize;

    for line in content.lines() {
        if line.starts_with("flags") {
            if line.contains("avx512f") {
                simd = CpuSimd::Avx512;
            } else if line.contains("avx2") && simd != CpuSimd::Avx512 {
                simd = CpuSimd::Avx2;
            }
        } else if line.starts_with("cpu cores") {
            if let Some(val) = line.split(':').nth(1) {
                if let Ok(n) = val.trim().parse::<usize>() {
                    physical_cores = physical_cores.max(n);
                }
            }
        }
    }

    if physical_cores == 0 {
        physical_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
    }
    CpuInfo {
        physical_cores,
        simd,
    }
}

/// Parse `nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits` output (MiB)
/// into bytes, taking the largest GPU when multiple devices are reported.
pub fn parse_nvidia_smi_mib(output: &str) -> Option<u64> {
    output
        .lines()
        .filter_map(|line| line.trim().parse::<u64>().ok())
        .max()
        .map(|mib| mib.saturating_mul(1024 * 1024))
}

/// Fallback VRAM probe for NVIDIA GPUs whose sysfs `mem_info_vram_total` is absent or 0.
pub fn probe_nvidia_vram_bytes() -> Option<u64> {
    let out = Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_nvidia_smi_mib(&String::from_utf8_lossy(&out.stdout))
}

/// Probe `/sys/class/drm` and `/proc/cpuinfo` on Linux.
pub fn probe_host_hardware() -> (Vec<GpuDeviceInfo>, CpuInfo) {
    let cpu = fs::read_to_string("/proc/cpuinfo")
        .map(|s| parse_cpuinfo(&s))
        .unwrap_or(CpuInfo {
            physical_cores: 4,
            simd: CpuSimd::Avx2,
        });

    let mut gpus = Vec::new();
    let drm = Path::new("/sys/class/drm");
    if let Ok(entries) = fs::read_dir(drm) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("card") || name.contains('-') {
                continue;
            }
            let dev = entry.path().join("device");
            let vendor_hex = fs::read_to_string(dev.join("vendor"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let uevent = fs::read_to_string(dev.join("uevent")).unwrap_or_default();
            let driver = uevent
                .lines()
                .find_map(|l| l.strip_prefix("DRIVER="))
                .unwrap_or("")
                .trim()
                .to_string();
            let mut vram_bytes = fs::read_to_string(dev.join("mem_info_vram_total"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);
            if driver == "nvidia" && vram_bytes == 0 {
                if let Some(smi_bytes) = probe_nvidia_vram_bytes() {
                    vram_bytes = smi_bytes;
                }
            }
            if !driver.is_empty() {
                gpus.push(GpuDeviceInfo {
                    vendor_hex,
                    driver,
                    vram_bytes,
                });
            }
        }
    }

    (gpus, cpu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_cuda_for_nvidia_4gb_plus() {
        let gpus = vec![GpuDeviceInfo {
            vendor_hex: "0x10de".into(),
            driver: "nvidia".into(),
            vram_bytes: 8 * 1024 * 1024 * 1024,
        }];
        let cpu = CpuInfo { physical_cores: 8, simd: CpuSimd::Avx2 };
        let b = select_backend(&gpus, &cpu);
        assert_eq!(b, InferenceBackend::Cuda { ngl: 99, flash_attn: true });
        assert_eq!(b.llama_server_args(), vec!["-ngl", "99", "-fa", "on"]);
    }

    #[test]
    fn selects_vulkan_for_amdgpu_and_intel_xe() {
        let cpu = CpuInfo { physical_cores: 6, simd: CpuSimd::Avx2 };
        let amd = vec![GpuDeviceInfo { vendor_hex: "0x1002".into(), driver: "amdgpu".into(), vram_bytes: 0 }];
        assert_eq!(select_backend(&amd, &cpu), InferenceBackend::VulkanAmd { coopmat2: true, flash_attn: true });

        let xe = vec![GpuDeviceInfo { vendor_hex: "0x8086".into(), driver: "xe".into(), vram_bytes: 0 }];
        assert_eq!(select_backend(&xe, &cpu), InferenceBackend::VulkanIntelXe);
    }

    #[test]
    fn forces_cpu_only_ngl_0_on_non_xe_intel_i915_uhd() {
        let gpus = vec![GpuDeviceInfo {
            vendor_hex: "0x8086".into(),
            driver: "i915".into(),
            vram_bytes: 0,
        }];
        let cpu = CpuInfo { physical_cores: 4, simd: CpuSimd::Avx2 };
        let b = select_backend(&gpus, &cpu);
        assert_eq!(b, InferenceBackend::CpuOnly { ngl: 0, threads: 4, simd: CpuSimd::Avx2 });
        assert_eq!(b.llama_server_args(), vec!["-ngl", "0", "-t", "4"]);
    }

    #[test]
    fn parses_nvidia_smi_vram_mib_fallback() {
        assert_eq!(parse_nvidia_smi_mib("8192\n"), Some(8 * 1024 * 1024 * 1024));
        assert_eq!(
            parse_nvidia_smi_mib("4096\n12288\n"),
            Some(12 * 1024 * 1024 * 1024)
        );
        assert_eq!(parse_nvidia_smi_mib("not available\n"), None);
    }
}
