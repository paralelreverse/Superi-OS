//! Out-of-process Phase 6 Unified Settings Extensions served over D-Bus
//! (`org.ultima.SettingsExtension` at `org.ultima.SettingsExtension.Phase6`):
//! - `/org/ultima/SettingsExtension/StructuralThemes`
//! - `/org/ultima/SettingsExtension/WindowsDualBoot`
//! - `/org/ultima/SettingsExtension/AndroidAtl`
//! - `/org/ultima/SettingsExtension/ComputerUse`

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use ultima_android_atl::launcher::probe_atl_runtime;
use ultima_android_atl::registry::{list_installed, AtlPaths};
use ultima_settings_ext_protocol::{
    DeclarativeWidget, ExtensionMetadata, ExtensionPageSchema, ExtensionSection,
};
use ultima_themer::apply::{apply_pack, apply_shader, load_state, restore_ultima_default, ThemerPaths};
use ultima_themer::packs::ThemePackId;
use ultima_themer::shaders::ShaderPresetId;
use ultima_winmigrate::dualboot::{build_readonly_mount_command, query_live_efi_state};
use ultima_winmigrate::migrator::discover_profiles;
use ultima_winmigrate::preflight::run_live_preflight;
use zbus::{interface, ConnectionBuilder};

pub const BUS_NAME: &str = "org.ultima.SettingsExtension.Phase6";
pub const PATH_THEMES: &str = "/org/ultima/SettingsExtension/StructuralThemes";
pub const PATH_DUALBOOT: &str = "/org/ultima/SettingsExtension/WindowsDualBoot";
pub const PATH_ATL: &str = "/org/ultima/SettingsExtension/AndroidAtl";
pub const PATH_COMPUTER_USE: &str = "/org/ultima/SettingsExtension/ComputerUse";

#[derive(Debug, Clone)]
pub struct Phase6ExtState {
    pub selected_pack: ThemePackId,
    pub selected_shader: ShaderPresetId,
    pub atl_default_network: bool,
    pub computer_use_enabled: bool,
    pub require_step_confirmation: bool,
    pub max_steps: f32,
    pub last_status: String,
    pub themer_paths: ThemerPaths,
    pub atl_paths: AtlPaths,
    pub settings_json_path: PathBuf,
}

impl Phase6ExtState {
    pub fn from_env() -> Self {
        let config_root = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".config")
            });
        let settings_json_path = config_root.join("ultima/settings.json");
        let themer_paths = ThemerPaths::from_env();
        let t_state = load_state(&themer_paths);
        let (cu_enabled, req_confirm, max_steps) = load_computer_use_flags(&settings_json_path);

        Self {
            selected_pack: t_state.active_pack,
            selected_shader: t_state.active_shader,
            atl_default_network: false,
            computer_use_enabled: cu_enabled,
            require_step_confirmation: req_confirm,
            max_steps,
            last_status: "Ready".into(),
            themer_paths,
            atl_paths: AtlPaths::from_env(),
            settings_json_path,
        }
    }

    pub fn persist_computer_use_flags(&self) {
        let mut val = fs::read_to_string(&self.settings_json_path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "computer_use_enabled".into(),
                serde_json::json!(self.computer_use_enabled),
            );
            obj.insert(
                "computer_use_require_confirmation".into(),
                serde_json::json!(self.require_step_confirmation),
            );
            obj.insert(
                "computer_use_max_steps".into(),
                serde_json::json!(self.max_steps.round() as u32),
            );
        }
        if let Some(parent) = self.settings_json_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(
            &self.settings_json_path,
            serde_json::to_string_pretty(&val).unwrap_or_default(),
        );
    }
}

fn load_computer_use_flags(path: &PathBuf) -> (bool, bool, f32) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (false, true, 12.0);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (false, true, 12.0);
    };
    let enabled = val
        .get("computer_use_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let confirm = val
        .get("computer_use_require_confirmation")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let max_steps = val
        .get("computer_use_max_steps")
        .and_then(|v| v.as_f64())
        .unwrap_or(12.0)
        .clamp(4.0, 20.0) as f32;
    (enabled, confirm, max_steps)
}

pub fn themes_schema(st: &Phase6ExtState) -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "structural-themes".into(),
            title: "Structural Themes & Shaders".into(),
            icon_name: "preferences-desktop-theme-symbolic".into(),
            subtitle: "Phase 6 · Aero Glass, XP Luna, FruitOS Aqua & GLSL animations".into(),
        },
        sections: vec![ExtensionSection {
            title: "Theme Packs & Compositor Shaders".into(),
            widgets: vec![
                DeclarativeWidget::Dropdown {
                    id: "theme_pack".into(),
                    label: "Structural Theme Pack".into(),
                    options: ThemePackId::ALL.iter().map(|p| p.id().to_string()).collect(),
                    selected: st.selected_pack.id().to_string(),
                },
                DeclarativeWidget::Dropdown {
                    id: "animation_shader".into(),
                    label: "Window Close Shader (GLSL ES 3.00)".into(),
                    options: ShaderPresetId::ALL.iter().map(|s| s.id().to_string()).collect(),
                    selected: st.selected_shader.id().to_string(),
                },
                DeclarativeWidget::ActionButton {
                    id: "apply_pack".into(),
                    label: "Apply Selected Pack".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "apply_shader".into(),
                    label: "Apply Selected Shader".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "restore_default".into(),
                    label: "Restore ProtOS Default".into(),
                },
            ],
        }],
    }
}

pub fn dualboot_schema(st: &Phase6ExtState) -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "windows-dualboot".into(),
            title: "Windows Dual-Boot & Migration".into(),
            icon_name: "drive-harddisk-system-symbolic".into(),
            subtitle: "BitLocker/NTFS read-only pre-flight · BootNext · copy-only migrator".into(),
        },
        sections: vec![ExtensionSection {
            title: "Pre-Flight & Safe Switch".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: "Non-Destructive Mode Active".into(),
                    detail: format!("Last status: {}", st.last_status),
                },
                DeclarativeWidget::ActionButton {
                    id: "run_preflight".into(),
                    label: "Run BitLocker & NTFS Pre-Flight".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "inspect_efi".into(),
                    label: "Inspect EFI Boot Entries".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "mount_win_ro".into(),
                    label: "Mount Windows C: Read-Only".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "scan_profiles_dry".into(),
                    label: "Dry-Run Profile Migration Scan".into(),
                },
            ],
        }],
    }
}

pub fn atl_schema(st: &Phase6ExtState) -> ExtensionPageSchema {
    let probe = probe_atl_runtime();
    let installed_count = list_installed(&st.atl_paths).map(|v| v.len()).unwrap_or(0);
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "android-atl".into(),
            title: "Android Apps (ATL)".into(),
            icon_name: "smartphone-symbolic".into(),
            subtitle: "Container-free Android Translation Layer inside bubblewrap".into(),
        },
        sections: vec![ExtensionSection {
            title: "Runtime & Sandbox Defaults".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: if probe.ready {
                        "ATL Runtime Ready".into()
                    } else {
                        "Not Installed (Optional Phase 6 Runtime)".into()
                    },
                    detail: probe.guidance,
                },
                DeclarativeWidget::StatusBanner {
                    title: "Installed Android APKs".into(),
                    detail: format!("{installed_count} APK(s) registered in user sandbox"),
                },
                DeclarativeWidget::Toggle {
                    id: "atl_default_network".into(),
                    label: "Allow Network by Default for New APKs".into(),
                    description: Some("Keep OFF for GrapheneOS-style zero-trust isolation.".into()),
                    value: st.atl_default_network,
                },
                DeclarativeWidget::ActionButton {
                    id: "atl_probe".into(),
                    label: "Probe ATL Runtime".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "atl_list".into(),
                    label: "List Installed Android APKs".into(),
                },
            ],
        }],
    }
}

pub fn computer_use_schema(st: &Phase6ExtState) -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "computer-use".into(),
            title: "Visual Computer Use".into(),
            icon_name: "input-mouse-symbolic".into(),
            subtitle: "Opt-in local ScreenCast + libei fallback (default OFF)".into(),
        },
        sections: vec![ExtensionSection {
            title: "Safety Gates & Readiness".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "computer_use_enabled".into(),
                    label: "Enable Opt-In Visual Computer Use".into(),
                    description: Some("Uses local loopback VLM only. Off by default on 8 GB RAM.".into()),
                    value: st.computer_use_enabled,
                },
                DeclarativeWidget::Toggle {
                    id: "require_step_confirmation".into(),
                    label: "Require Confirmation Before Every GUI Action".into(),
                    description: Some("Password managers, Polkit, and lock screens are always blocked.".into()),
                    value: st.require_step_confirmation,
                },
                DeclarativeWidget::Slider {
                    id: "max_steps".into(),
                    label: "Maximum Steps Per Session".into(),
                    min: 4.0,
                    max: 20.0,
                    value: st.max_steps,
                },
                DeclarativeWidget::ActionButton {
                    id: "cu_check_readiness".into(),
                    label: "Check 8 GB RAM & VLM Grounding Readiness".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "cu_abort".into(),
                    label: "Abort Active Session".into(),
                },
            ],
        }],
    }
}

pub fn apply_widget_update(st: &mut Phase6ExtState, widget_id: &str, value_json: &str) -> bool {
    let clean = value_json.trim().trim_matches('"');
    match widget_id {
        "theme_pack" => {
            if let Some(p) = ThemePackId::from_id(clean) {
                st.selected_pack = p;
                true
            } else {
                false
            }
        }
        "animation_shader" => {
            if let Some(s) = ShaderPresetId::from_id(clean) {
                st.selected_shader = s;
                true
            } else {
                false
            }
        }
        "atl_default_network" => {
            if let Ok(v) = clean.parse::<bool>() {
                st.atl_default_network = v;
                true
            } else {
                false
            }
        }
        "computer_use_enabled" => {
            if let Ok(v) = clean.parse::<bool>() {
                st.computer_use_enabled = v;
                st.persist_computer_use_flags();
                true
            } else {
                false
            }
        }
        "require_step_confirmation" => {
            if let Ok(v) = clean.parse::<bool>() {
                st.require_step_confirmation = v;
                st.persist_computer_use_flags();
                true
            } else {
                false
            }
        }
        "max_steps" => {
            if let Ok(v) = clean.parse::<f32>() {
                st.max_steps = v.clamp(4.0, 20.0);
                st.persist_computer_use_flags();
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

pub fn run_action(st: &mut Phase6ExtState, action_id: &str) -> String {
    if let Some(rest) = action_id.strip_prefix("__set_widget__:") {
        if let Some((wid, val)) = rest.split_once(':') {
            let ok = apply_widget_update(st, wid, val);
            return format!("set:{wid}={val} ({ok})");
        }
    }

    let msg = match action_id {
        "apply_pack" => match apply_pack(&st.themer_paths, st.selected_pack) {
            Ok(_) => format!("Applied theme pack: {}", st.selected_pack.display_name()),
            Err(e) => format!("Failed to apply pack: {e}"),
        },
        "apply_shader" => match apply_shader(&st.themer_paths, st.selected_shader) {
            Ok(_) => format!("Applied GLSL shader: {}", st.selected_shader.display_name()),
            Err(e) => format!("Failed to apply shader: {e}"),
        },
        "restore_default" => match restore_ultima_default(&st.themer_paths) {
            Ok(_) => {
                st.selected_pack = ThemePackId::UltimaDefault;
                st.selected_shader = ShaderPresetId::None;
                "Restored ProtOS Default dark frosted glass (#D4A853, 0px border).".into()
            }
            Err(e) => format!("Failed to restore default: {e}"),
        },
        "run_preflight" => {
            let report = run_live_preflight();
            format!(
                "Pre-flight: {:?} ({} Windows partition(s))",
                report.overall_status,
                report.windows_partitions.len()
            )
        }
        "inspect_efi" => match query_live_efi_state() {
            Ok(efi) => format!(
                "EFI entries: {} (Windows entries: {})",
                efi.entries.len(),
                efi.entries.iter().filter(|e| e.is_windows).count()
            ),
            Err(e) => format!("efibootmgr unavailable: {e}"),
        },
        "mount_win_ro" => {
            let report = run_live_preflight();
            match report.windows_partitions.first() {
                Some(part) => {
                    let cmd = build_readonly_mount_command(&part.device);
                    Command::new(&cmd[0])
                        .args(&cmd[1..])
                        .output()
                        .ok()
                        .map(|o| {
                            if o.status.success() {
                                String::from_utf8_lossy(&o.stdout).trim().to_string()
                            } else {
                                format!("Read-only mount returned: {}", String::from_utf8_lossy(&o.stderr).trim())
                            }
                        })
                        .unwrap_or_else(|| "udisksctl unavailable in current session".into())
                }
                None => "No Windows partition found to mount.".into(),
            }
        }
        "scan_profiles_dry" => {
            let report = run_live_preflight();
            let mp = report
                .windows_partitions
                .iter()
                .find_map(|p| p.mountpoint.clone());
            match mp {
                Some(mount) => match discover_profiles(mount.as_ref()) {
                    Ok(profiles) => format!("Dry-run found {} profile(s) under {mount}/Users", profiles.len()),
                    Err(e) => format!("Scan failed: {e}"),
                },
                None => "No mounted Windows partition found. Mount read-only first.".into(),
            }
        }
        "atl_probe" => {
            let p = probe_atl_runtime();
            format!("ready={} · {}", p.ready, p.guidance)
        }
        "atl_list" => match list_installed(&st.atl_paths) {
            Ok(apps) if apps.is_empty() => "No Android APKs installed yet.".into(),
            Ok(apps) => apps
                .into_iter()
                .map(|a| format!("{} ({})", a.label, a.package_id))
                .collect::<Vec<_>>()
                .join(", "),
            Err(e) => format!("List failed: {e}"),
        },
        "cu_check_readiness" => Command::new("ultima-computer-use")
            .arg("--check")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ultima-computer-use binary unavailable in current session".into()),
        "cu_abort" => Command::new("busctl")
            .args([
                "--user",
                "call",
                "org.ultima.AI.ComputerUse",
                "/org/ultima/AI/ComputerUse",
                "org.ultima.AI.ComputerUse",
                "AbortSession",
            ])
            .output()
            .ok()
            .map(|o| {
                if o.status.success() {
                    "Aborted active Computer Use session.".into()
                } else {
                    "Computer Use daemon not active.".into()
                }
            })
            .unwrap_or_else(|| "busctl unavailable".into()),
        _ => format!("ok:{action_id}"),
    };
    st.last_status = msg.clone();
    msg
}

#[derive(Clone, Copy)]
enum Phase6Kind {
    Themes,
    DualBoot,
    Atl,
    ComputerUse,
}

struct Phase6ExtensionService {
    kind: Phase6Kind,
    state: Arc<Mutex<Phase6ExtState>>,
}

#[interface(name = "org.ultima.SettingsExtension")]
impl Phase6ExtensionService {
    fn get_page_schema(&self) -> String {
        let st = self.state.lock().unwrap();
        let schema = match self.kind {
            Phase6Kind::Themes => themes_schema(&st),
            Phase6Kind::DualBoot => dualboot_schema(&st),
            Phase6Kind::Atl => atl_schema(&st),
            Phase6Kind::ComputerUse => computer_use_schema(&st),
        };
        serde_json::to_string(&schema).unwrap_or_else(|_| "{}".into())
    }

    fn set_widget_value(&self, widget_id: &str, value_json: &str) -> bool {
        let mut st = self.state.lock().unwrap();
        tracing::info!(%widget_id, %value_json, "Phase 6 extension value updated");
        apply_widget_update(&mut st, widget_id, value_json)
    }

    fn trigger_action(&self, action_id: &str) -> String {
        let mut st = self.state.lock().unwrap();
        tracing::info!(%action_id, "Phase 6 extension action triggered");
        run_action(&mut st, action_id)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_ext_phase6=info")
        .init();

    let state = Arc::new(Mutex::new(Phase6ExtState::from_env()));
    let _conn = ConnectionBuilder::session()?
        .name(BUS_NAME)?
        .serve_at(
            PATH_THEMES,
            Phase6ExtensionService {
                kind: Phase6Kind::Themes,
                state: Arc::clone(&state),
            },
        )?
        .serve_at(
            PATH_DUALBOOT,
            Phase6ExtensionService {
                kind: Phase6Kind::DualBoot,
                state: Arc::clone(&state),
            },
        )?
        .serve_at(
            PATH_ATL,
            Phase6ExtensionService {
                kind: Phase6Kind::Atl,
                state: Arc::clone(&state),
            },
        )?
        .serve_at(
            PATH_COMPUTER_USE,
            Phase6ExtensionService {
                kind: Phase6Kind::ComputerUse,
                state: Arc::clone(&state),
            },
        )?
        .build()
        .await?;

    tracing::info!("ultima-ext-phase6 serving 4 Phase 6 Settings Extensions over D-Bus");
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(name: &str) -> (PathBuf, Phase6ExtState) {
        let root = std::env::temp_dir().join(format!(
            "ultima_ext_phase6_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Phase6ExtState {
            selected_pack: ThemePackId::UltimaDefault,
            selected_shader: ShaderPresetId::None,
            atl_default_network: false,
            computer_use_enabled: false,
            require_step_confirmation: true,
            max_steps: 12.0,
            last_status: "Ready".into(),
            themer_paths: ThemerPaths::under_config_root(root.join("config")),
            atl_paths: AtlPaths::under_root(root.join("atl")),
            settings_json_path: root.join("config/ultima/settings.json"),
        };
        (root, st)
    }

    #[test]
    fn builds_all_4_schemas_and_handles_dropdown_updates_and_persistence() {
        let (root, mut st) = test_state("schemas");
        assert_eq!(themes_schema(&st).meta.id, "structural-themes");
        assert_eq!(dualboot_schema(&st).meta.id, "windows-dualboot");
        assert_eq!(atl_schema(&st).meta.id, "android-atl");
        assert_eq!(computer_use_schema(&st).meta.id, "computer-use");

        let _ = run_action(&mut st, "__set_widget__:theme_pack:fruitos-aqua");
        assert_eq!(st.selected_pack, ThemePackId::FruitOsAqua);
        let msg = run_action(&mut st, "apply_pack");
        assert!(msg.contains("FruitOS Aqua"));

        let _ = run_action(&mut st, "__set_widget__:animation_shader:window-fire-close");
        let msg2 = run_action(&mut st, "apply_shader");
        assert!(msg2.contains("Window Fire Close"));

        let msg3 = run_action(&mut st, "restore_default");
        assert!(msg3.contains("Restored ProtOS Default"));
        assert_eq!(st.selected_pack, ThemePackId::UltimaDefault);

        assert!(apply_widget_update(&mut st, "computer_use_enabled", "true"));
        assert!(apply_widget_update(&mut st, "max_steps", "16"));
        let (en, conf, max) = load_computer_use_flags(&st.settings_json_path);
        assert!(en);
        assert!(conf);
        assert_eq!(max, 16.0);

        let _ = fs::remove_dir_all(&root);
    }
}
