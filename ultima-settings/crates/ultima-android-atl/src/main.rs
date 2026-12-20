//! `ultima-atl` CLI — container-free Android Translation Layer APK inspector,
//! installer, sandboxed launcher, and uninstaller.

use std::path::Path;
use std::process::Command;
use ultima_android_atl::launcher::{build_sandboxed_atl_command, probe_atl_runtime};
use ultima_android_atl::permissions::inspect_apk;
use ultima_android_atl::registry::{install_apk, list_installed, load_policy, uninstall_app, AtlPaths};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_android_atl=info")
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = AtlPaths::from_env();

    match args.first().map(String::as_str) {
        Some("probe") => {
            let probe = probe_atl_runtime();
            println!("{}", serde_json::to_string_pretty(&probe).unwrap_or_default());
        }
        Some("inspect") => {
            let Some(apk) = args.get(1) else {
                eprintln!("Usage: ultima-atl inspect <path/to/app.apk>");
                std::process::exit(2);
            };
            match inspect_apk(Path::new(apk)) {
                Ok(report) => println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default()),
                Err(e) => {
                    eprintln!("Inspect failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("install") => {
            let Some(apk) = args.get(1) else {
                eprintln!("Usage: ultima-atl install <path/to/app.apk>");
                std::process::exit(2);
            };
            match install_apk(&paths, Path::new(apk)) {
                Ok(app) => println!("{}", serde_json::to_string_pretty(&app).unwrap_or_default()),
                Err(e) => {
                    eprintln!("Install failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("list") => match list_installed(&paths) {
            Ok(apps) => println!("{}", serde_json::to_string_pretty(&apps).unwrap_or_default()),
            Err(e) => {
                eprintln!("List failed: {e}");
                std::process::exit(1);
            }
        },
        Some("uninstall") => {
            let Some(pkg) = args.get(1) else {
                eprintln!("Usage: ultima-atl uninstall <package.id>");
                std::process::exit(2);
            };
            match uninstall_app(&paths, pkg) {
                Ok(()) => println!("Uninstalled {pkg}"),
                Err(e) => {
                    eprintln!("Uninstall failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("launch") => {
            let Some(pkg) = args.get(1) else {
                eprintln!("Usage: ultima-atl launch <package.id>");
                std::process::exit(2);
            };
            let runtime = probe_atl_runtime();
            let policy = match load_policy(&paths, pkg) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            let apk_path = paths.apks_dir.join(format!("{pkg}.apk"));
            let data_dir = paths.apps_dir.join(pkg);
            let wl = std::env::var("WAYLAND_DISPLAY").ok();
            let xdg = std::env::var("XDG_RUNTIME_DIR").ok();
            let cmd = match build_sandboxed_atl_command(
                &apk_path,
                &data_dir,
                &policy,
                &runtime,
                wl.as_deref(),
                xdg.as_deref(),
            ) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            let status = Command::new(&cmd[0]).args(&cmd[1..]).status();
            match status {
                Ok(s) => std::process::exit(s.code().unwrap_or(1)),
                Err(e) => {
                    eprintln!("Failed to launch sandboxed ATL process: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("Usage: ultima-atl <probe|inspect <apk>|install <apk>|list|launch <pkg>|uninstall <pkg>>");
            std::process::exit(2);
        }
    }
}
