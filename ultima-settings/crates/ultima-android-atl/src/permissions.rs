//! APK ABI inspection, Android→Ultima permission bucketing, compatibility
//! classification, and default zero-trust `AtlAppPolicy`.

use crate::axml::{parse_binary_manifest, ApkManifest};
use crate::zip_reader::{list_zip_entries, read_apk_entry_bytes};
use crate::AtlError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum UltimaPermissionBucket {
    Network,
    Microphone,
    Camera,
    Storage,
    Location,
    Notifications,
    Background,
    Other,
}

pub fn map_android_permission(perm: &str) -> UltimaPermissionBucket {
    match perm {
        "android.permission.INTERNET"
        | "android.permission.ACCESS_NETWORK_STATE"
        | "android.permission.ACCESS_WIFI_STATE" => UltimaPermissionBucket::Network,
        "android.permission.RECORD_AUDIO" => UltimaPermissionBucket::Microphone,
        "android.permission.CAMERA" => UltimaPermissionBucket::Camera,
        p if p.contains("EXTERNAL_STORAGE")
            || p.contains("READ_MEDIA_")
            || p.contains("MANAGE_EXTERNAL_STORAGE") =>
        {
            UltimaPermissionBucket::Storage
        }
        p if p.contains("LOCATION") => UltimaPermissionBucket::Location,
        "android.permission.POST_NOTIFICATIONS" => UltimaPermissionBucket::Notifications,
        "android.permission.FOREGROUND_SERVICE"
        | "android.permission.RECEIVE_BOOT_COMPLETED"
        | "android.permission.WAKE_LOCK" => UltimaPermissionBucket::Background,
        _ => UltimaPermissionBucket::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbiSummary {
    pub has_dex: bool,
    pub abis: Vec<String>,
    pub has_x86_64: bool,
    pub has_arm_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtlCompatibilityTier {
    ReadyNative,
    NeedsArmBridge,
    PlayServicesWarning,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlAppPolicy {
    pub package_id: String,
    pub allow_network: bool,
    pub mic_mode: String,
    pub camera_mode: String,
    pub storage_scope: String,
    pub background_access: bool,
    pub gpu_accel: bool,
}

impl AtlAppPolicy {
    /// Strict zero-trust default matching Ultima OS GrapheneOS-benchmark security.
    pub fn zero_trust_default(package_id: &str) -> Self {
        Self {
            package_id: package_id.to_string(),
            allow_network: false,
            mic_mode: "deny".into(),
            camera_mode: "deny".into(),
            storage_scope: "none".into(),
            background_access: false,
            gpu_accel: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApkInspectionReport {
    pub manifest: ApkManifest,
    pub abis: AbiSummary,
    pub permission_summary: Vec<UltimaPermissionBucket>,
    pub uses_play_services: bool,
    pub compatibility_tier: AtlCompatibilityTier,
    pub notes: Vec<String>,
    pub default_policy: AtlAppPolicy,
}

pub fn inspect_apk(apk_path: &Path) -> Result<ApkInspectionReport, AtlError> {
    let raw = fs::read(apk_path)?;
    let entries = list_zip_entries(&raw)?;

    let has_dex = entries.iter().any(|e| e.name.ends_with(".dex"));
    let mut abi_set = BTreeSet::new();
    for e in &entries {
        if let Some(rest) = e.name.strip_prefix("lib/") {
            if let Some((abi, _)) = rest.split_once('/') {
                abi_set.insert(abi.to_string());
            }
        }
    }
    let abis: Vec<String> = abi_set.into_iter().collect();
    let has_x86_64 = abis.iter().any(|a| a == "x86_64");
    let has_arm_only = !abis.is_empty() && !has_x86_64;

    let manifest_bytes = read_apk_entry_bytes(apk_path, "AndroidManifest.xml")?;
    let manifest = parse_binary_manifest(&manifest_bytes)?;

    let mut buckets = BTreeSet::new();
    let mut uses_play_services = false;
    for perm in &manifest.uses_permissions {
        buckets.insert(map_android_permission(perm));
        if perm.contains("com.google.android.gms") || perm.contains("com.google.android.c2dm") {
            uses_play_services = true;
        }
    }
    if manifest
        .activities
        .iter()
        .any(|a| a.contains("com.google.android.gms"))
    {
        uses_play_services = true;
    }

    let mut notes = Vec::new();
    let compatibility_tier = if !has_dex {
        notes.push("APK contains no classes.dex bytecode.".into());
        AtlCompatibilityTier::Unsupported
    } else if uses_play_services {
        notes.push(
            "APK references Google Play Services; core features may require microG or degrade under ATL."
                .into(),
        );
        AtlCompatibilityTier::PlayServicesWarning
    } else if has_arm_only {
        notes.push(
            "Native libraries are ARM-only; requires libhoudini/arm64 translation bridge on x86_64."
                .into(),
        );
        AtlCompatibilityTier::NeedsArmBridge
    } else {
        notes.push("Ready for container-free Android Translation Layer execution.".into());
        AtlCompatibilityTier::ReadyNative
    };

    let default_policy = AtlAppPolicy::zero_trust_default(&manifest.package_name);
    Ok(ApkInspectionReport {
        manifest,
        abis: AbiSummary {
            has_dex,
            abis,
            has_x86_64,
            has_arm_only,
        },
        permission_summary: buckets.into_iter().collect(),
        uses_play_services,
        compatibility_tier,
        notes,
        default_policy,
    })
}
