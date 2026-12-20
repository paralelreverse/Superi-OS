//! CLI entry point for `ultima-winbox` (W1 + W8).
//!
//! Subcommands:
//! - `ultima-winbox run <slug> [--bottle <name>] [--exe <exe>]`
//! - `ultima-winbox install-exe <slug> <installer_path> [--bottle <name>] [--name <display_name>] [--run-once]`
//! - `ultima-winbox umu --game-id <id> --games-dir <dir> --exe <exe>`
//! - `ultima-winbox print-args <slug> [--bottle <name>] [--exe <exe>] [--installer <path>]`

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use ultima_security_core::windows_sandbox::{
    build_systemd_scoped_winbox_args, build_umu_bwrap_args, build_winbox_bwrap_args,
    sanitize_winapp_slug, winapp_data_root, WinboxPaths, INSTALLER_MOUNT_ROOT,
};
use ultima_winbox::bottles::{
    bottle_yml_path, build_bottle_create_inner_args, default_policy_store_path,
    ensure_bottles_internal_sandbox_disabled, load_policy_for_slug,
};
use ultima_winbox::desktop::write_winapp_desktop_entry;
use ultima_winbox::dosdevices::sync_wine_dosdevices;

fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn prepare_app_dirs(paths: &WinboxPaths, slug: &str, bottle_name: &str) -> (PathBuf, PathBuf) {
    let app_root = winapp_data_root(&paths.xdg_data_home, slug);
    let _ = fs::create_dir_all(&app_root);
    let bottle_yml = bottle_yml_path(&app_root, bottle_name);
    let _ = ensure_bottles_internal_sandbox_disabled(&bottle_yml);
    let dosdev = app_root
        .join("bottles/bottles")
        .join(bottle_name)
        .join("dosdevices");
    (bottle_yml, dosdev)
}

fn exec_command(argv: &[String]) -> ExitCode {
    let Some((prog, rest)) = argv.split_first() else {
        eprintln!("ultima-winbox: empty command");
        return ExitCode::FAILURE;
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = Command::new(prog).args(rest).exec();
        eprintln!("ultima-winbox: failed to exec {prog}: {err}");
        ExitCode::FAILURE
    }
    #[cfg(not(unix))]
    {
        let status = Command::new(prog).args(rest).status();
        match status {
            Ok(s) if s.success() => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        }
    }
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_winbox=info")
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("Usage: ultima-winbox <run|install-exe|umu|print-args> ...");
        return ExitCode::FAILURE;
    };

    let paths = WinboxPaths::from_env();
    let policy_path = default_policy_store_path();

    match sub {
        "print-args" => {
            let Some(raw_slug) = args.get(1) else {
                eprintln!("Usage: ultima-winbox print-args <slug> [--bottle <name>] [--exe <exe>] [--installer <path>]");
                return ExitCode::FAILURE;
            };
            let slug = sanitize_winapp_slug(raw_slug);
            let policy = load_policy_for_slug(&policy_path, &slug);
            let bottle = parse_flag_value(&args, "--bottle")
                .or_else(|| policy.bottle_name.clone())
                .unwrap_or_else(|| slug.clone());
            let exe = parse_flag_value(&args, "--exe")
                .or_else(|| policy.executable.clone())
                .unwrap_or_else(|| "app.exe".into());
            let installer = parse_flag_value(&args, "--installer").map(PathBuf::from);
            let inner = vec![
                "bottles-cli".into(),
                "run".into(),
                "-b".into(),
                bottle,
                "-p".into(),
                exe,
            ];
            let (bwrap_args, drives) =
                build_winbox_bwrap_args(&slug, &policy, &paths, installer.as_deref(), &inner);
            let out = serde_json::json!({
                "scope_unit": format!("app-ultima-bottle-{slug}.scope"),
                "bwrap_args": bwrap_args,
                "drives": drives,
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            ExitCode::SUCCESS
        }
        "run" => {
            let Some(raw_slug) = args.get(1) else {
                eprintln!("Usage: ultima-winbox run <slug> [--bottle <name>] [--exe <exe>]");
                return ExitCode::FAILURE;
            };
            let slug = sanitize_winapp_slug(raw_slug);
            let policy = load_policy_for_slug(&policy_path, &slug);
            let bottle = parse_flag_value(&args, "--bottle")
                .or_else(|| policy.bottle_name.clone())
                .unwrap_or_else(|| slug.clone());
            let exe = parse_flag_value(&args, "--exe")
                .or_else(|| policy.executable.clone())
                .unwrap_or_else(|| "app.exe".into());

            let (_bottle_yml, dosdev) = prepare_app_dirs(&paths, &slug, &bottle);
            let inner = vec![
                "bottles-cli".into(),
                "run".into(),
                "-b".into(),
                bottle,
                "-p".into(),
                exe,
            ];
            let (bwrap_args, drives) =
                build_winbox_bwrap_args(&slug, &policy, &paths, None, &inner);
            if let Err(err) = sync_wine_dosdevices(&dosdev, &drives, false) {
                tracing::warn!(%err, "Could not sync Wine dosdevices");
            }
            let scope = format!("app-ultima-bottle-{slug}.scope");
            let full = build_systemd_scoped_winbox_args(&scope, &bwrap_args);
            exec_command(&full)
        }
        "install-exe" => {
            let (Some(raw_slug), Some(installer_arg)) = (args.get(1), args.get(2)) else {
                eprintln!("Usage: ultima-winbox install-exe <slug> <installer_path> [--bottle <name>] [--name <display_name>] [--run-once]");
                return ExitCode::FAILURE;
            };
            let slug = sanitize_winapp_slug(raw_slug);
            let installer_path = Path::new(installer_arg);
            let policy = load_policy_for_slug(&policy_path, &slug);
            let bottle = parse_flag_value(&args, "--bottle")
                .or_else(|| policy.bottle_name.clone())
                .unwrap_or_else(|| slug.clone());
            let display_name = parse_flag_value(&args, "--name")
                .or_else(|| policy.display_name.clone())
                .unwrap_or_else(|| slug.clone());
            let run_once = args.iter().any(|a| a == "--run-once");

            let filename = installer_path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("installer.exe");
            let sandbox_installer = format!("{INSTALLER_MOUNT_ROOT}/{filename}");

            let (bottle_yml, dosdev) = prepare_app_dirs(&paths, &slug, &bottle);
            let scope = format!("app-ultima-bottle-{slug}.scope");

            // Create the bottle first inside the exact same sandbox & XDG_DATA_HOME if missing.
            if !bottle_yml.is_file() {
                let create_inner = build_bottle_create_inner_args(&bottle);
                let (create_bwrap, _) =
                    build_winbox_bwrap_args(&slug, &policy, &paths, None, &create_inner);
                let create_full = build_systemd_scoped_winbox_args(&scope, &create_bwrap);
                let Some((prog, rest)) = create_full.split_first() else {
                    eprintln!("ultima-winbox: empty bottle creation command");
                    return ExitCode::FAILURE;
                };
                match Command::new(prog).args(rest).status() {
                    Ok(s) if s.success() => {
                        if let Err(err) = ensure_bottles_internal_sandbox_disabled(&bottle_yml) {
                            tracing::warn!(%err, "Could not disable Parameters.sandbox in bottle.yml");
                        }
                    }
                    Ok(s) => {
                        eprintln!("ultima-winbox: failed to create bottle '{bottle}' (exit {s})");
                        return ExitCode::FAILURE;
                    }
                    Err(err) => {
                        eprintln!("ultima-winbox: failed to launch bottle creation: {err}");
                        return ExitCode::FAILURE;
                    }
                }
            }

            let inner = vec![
                "bottles-cli".into(),
                "run".into(),
                "-b".into(),
                bottle,
                "-e".into(),
                sandbox_installer,
            ];
            let (bwrap_args, drives) =
                build_winbox_bwrap_args(&slug, &policy, &paths, Some(installer_path), &inner);
            if let Err(err) = sync_wine_dosdevices(&dosdev, &drives, true) {
                tracing::warn!(%err, "Could not sync Wine dosdevices for installer");
            }
            if !run_once {
                let apps_dir = paths.xdg_data_home.join("applications");
                let _ = write_winapp_desktop_entry(
                    &apps_dir,
                    &slug,
                    &display_name,
                    "application-x-ms-dos-executable",
                );
            }
            let full = build_systemd_scoped_winbox_args(&scope, &bwrap_args);
            exec_command(&full)
        }
        "umu" => {
            let game_id = parse_flag_value(&args, "--game-id").unwrap_or_else(|| "game".into());
            let games_dir = parse_flag_value(&args, "--games-dir").unwrap_or_else(|| "~/Games".into());
            let Some(exe) = parse_flag_value(&args, "--exe") else {
                eprintln!("Usage: ultima-winbox umu --game-id <id> --games-dir <dir> --exe <exe>");
                return ExitCode::FAILURE;
            };
            let slug = sanitize_winapp_slug(&game_id);
            let bwrap_args = build_umu_bwrap_args(&game_id, &exe, &games_dir, &paths);
            let scope = format!("app-ultima-umu-{slug}.scope");
            let full = build_systemd_scoped_winbox_args(&scope, &bwrap_args);
            exec_command(&full)
        }
        other => {
            eprintln!("ultima-winbox: unknown subcommand '{other}'");
            ExitCode::FAILURE
        }
    }
}
