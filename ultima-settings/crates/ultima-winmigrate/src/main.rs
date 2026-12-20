//! `ultima-winmigrate` CLI — safe BitLocker/NTFS pre-flight checks, one-shot
//! Windows BootNext switching, and copy-only profile migration.

use std::path::PathBuf;
use ultima_winmigrate::dualboot::{execute_reboot_to_windows, plan_reboot_to_windows, query_live_efi_state};
use ultima_winmigrate::migrator::{discover_profiles, execute_migration, MigrationCategory};
use ultima_winmigrate::preflight::run_live_preflight;

fn receipt_dir() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".local/share")
        })
        .join("ultima/winmigrate-receipts")
}

fn target_home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_winmigrate=info")
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("preflight") => {
            let report = run_live_preflight();
            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        }
        Some("efi-list") => match query_live_efi_state() {
            Ok(state) => println!("{}", serde_json::to_string_pretty(&state).unwrap_or_default()),
            Err(e) => {
                eprintln!("efibootmgr unavailable: {e}");
                std::process::exit(1);
            }
        },
        Some("boot-windows") => {
            let confirmed = args.iter().any(|a| a == "--confirm");
            let state = match query_live_efi_state() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("efibootmgr unavailable: {e}");
                    std::process::exit(1);
                }
            };
            let plan = match plan_reboot_to_windows(&state) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            if !confirmed {
                println!("{}", serde_json::to_string_pretty(&plan).unwrap_or_default());
                eprintln!("Pass --confirm to execute one-shot BootNext switch.");
                return;
            }
            match execute_reboot_to_windows(&plan, true) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Some("scan-profiles") => {
            let Some(mount) = args.get(1) else {
                eprintln!("Usage: ultima-winmigrate scan-profiles <mountpoint>");
                std::process::exit(2);
            };
            match discover_profiles(mount.as_ref()) {
                Ok(profiles) => println!("{}", serde_json::to_string_pretty(&profiles).unwrap_or_default()),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Some("plan-migrate") | Some("migrate") => {
            let (Some(mount), Some(user)) = (args.get(1), args.get(2)) else {
                eprintln!("Usage: ultima-winmigrate migrate <mountpoint> <username> [--apply]");
                std::process::exit(2);
            };
            let apply = args[0] == "migrate" && args.iter().any(|a| a == "--apply");
            let profiles = match discover_profiles(mount.as_ref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            let Some(profile) = profiles.into_iter().find(|p| p.username == *user) else {
                eprintln!("Profile `{user}` not found under {mount}/Users");
                std::process::exit(1);
            };
            match execute_migration(
                &profile,
                MigrationCategory::DEFAULT_CATEGORIES,
                &target_home(),
                &receipt_dir(),
                !apply,
            ) {
                Ok(r) => println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default()),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("Usage: ultima-winmigrate <preflight|efi-list|boot-windows [--confirm]|scan-profiles <mount>|plan-migrate <mount> <user>|migrate <mount> <user> [--apply]>");
            std::process::exit(2);
        }
    }
}
