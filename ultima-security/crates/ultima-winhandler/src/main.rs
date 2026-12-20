//! CLI entry point for `ultima-winhandler` (W5).
//!
//! Usage:
//!   ultima-winhandler <file> [--json] [--force-windows] [--run-once] [--keep-as-app]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use ultima_winhandler::catalog::{parse_catalog_json, CatalogRecipe};
use ultima_winhandler::classifier::{classify_executable, ClassificationKind};
use ultima_winhandler::sha256::sha256_file_hex;
use ultima_winhandler::zorin_db::{
    builtin_native_alternatives, parse_zorin_db_json, NativeAlternative,
};

fn load_native_db() -> Vec<NativeAlternative> {
    let mut paths = vec![PathBuf::from("/usr/share/ultima/winhandler/zorin-app-db.json")];
    if let Some(data_local) = dirs::data_local_dir() {
        paths.push(data_local.join("ultima/winhandler/zorin-app-db.json"));
    }
    for p in paths {
        if let Ok(text) = fs::read_to_string(&p) {
            if let Ok(db) = parse_zorin_db_json(&text) {
                if !db.is_empty() {
                    return db;
                }
            }
        }
    }
    builtin_native_alternatives()
}

fn load_catalog() -> Vec<CatalogRecipe> {
    let mut paths = vec![PathBuf::from("/usr/share/ultima/winhandler/catalog.json")];
    if let Some(data_local) = dirs::data_local_dir() {
        paths.push(data_local.join("ultima/winhandler/catalog.json"));
    }
    for p in paths {
        if let Ok(text) = fs::read_to_string(&p) {
            if let Ok(cat) = parse_catalog_json(&text) {
                return cat;
            }
        }
    }
    Vec::new()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(file_arg) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("Usage: ultima-winhandler <file> [--json] [--force-windows] [--run-once] [--keep-as-app]");
        return ExitCode::FAILURE;
    };
    let as_json = args.iter().any(|a| a == "--json");
    let no_gui = args.iter().any(|a| a == "--no-gui");
    let force_windows = args.iter().any(|a| a == "--force-windows");
    let run_once = args.iter().any(|a| a == "--run-once");
    let keep_as_app = args.iter().any(|a| a == "--keep-as-app");

    // Double-clicking an .exe/.msi opens the native libcosmic dialog when a display is present.
    let has_display = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("DISPLAY").is_some();
    if !as_json && !no_gui && !run_once && !keep_as_app && !force_windows && has_display {
        match Command::new("ultima-winhandler-gui").arg(file_arg).status() {
            Ok(s) if s.success() => return ExitCode::SUCCESS,
            Ok(_) => return ExitCode::FAILURE,
            Err(err) => {
                eprintln!("ultima-winhandler: GUI unavailable ({err}); falling back to CLI output");
            }
        }
    }

    let file_path = Path::new(file_arg);
    let sha = if file_path.is_file() {
        sha256_file_hex(file_path).ok()
    } else {
        None
    };

    let native_db = load_native_db();
    let catalog = load_catalog();
    let decision = classify_executable(file_path, sha, &native_db, &catalog, force_windows);

    if as_json {
        println!("{}", serde_json::to_string_pretty(&decision).unwrap_or_default());
        return ExitCode::SUCCESS;
    }

    if decision.kind == ClassificationKind::PreferNativeAlternative && !(run_once || keep_as_app) {
        if let Some(alt) = &decision.native_alternative {
            println!("Native Linux alternative found: {}", alt.native_name);
            if let Some(fp) = &alt.flatpak_id {
                println!("  Flatpak: {fp}");
            }
            if let Some(url) = &alt.web_url {
                println!("  Website: {url}");
            }
            println!("Re-run with --force-windows --keep-as-app (or --run-once) to run in ultima-winbox.");
        }
        return ExitCode::SUCCESS;
    }

    if run_once || keep_as_app {
        let mut cmd = Command::new("ultima-winbox");
        cmd.arg("install-exe").arg(&decision.slug).arg(file_arg);
        if run_once && !keep_as_app {
            cmd.arg("--run-once");
        }
        match cmd.status() {
            Ok(s) if s.success() => ExitCode::SUCCESS,
            Ok(_) => ExitCode::FAILURE,
            Err(err) => {
                eprintln!("ultima-winhandler: failed to launch ultima-winbox: {err}");
                ExitCode::FAILURE
            }
        }
    } else {
        println!("{}", serde_json::to_string_pretty(&decision).unwrap_or_default());
        ExitCode::SUCCESS
    }
}
