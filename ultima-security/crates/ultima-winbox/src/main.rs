//! CLI entry point for `ultima-winbox` (W1 + W8).
//!
//! - `ultima-winbox install-exe <slug> <file> [--name <name>] [--run-once] [--network]`
//!   runs an installer (or keeps a program that needs none) and adds the menu entries. The last line
//!   it prints is JSON: `{"ok":true,"programs":["Notepad++"]}` or `{"ok":false,"message":"..."}`.
//! - `ultima-winbox run <slug> [--program <n>] [--exe <C:\...>]`
//! - `ultima-winbox umu --game-id <id> --games-dir <dir> --exe <exe>`
//! - `ultima-winbox print-args <slug> [--exe <C:\...>]`

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;
use ultima_security_core::policy::AppPermissionPolicy;
use ultima_security_core::windows_sandbox::{
    build_systemd_scoped_winbox_args, build_umu_bwrap_args, build_winbox_bwrap_args, sanitize_winapp_slug,
    winapp_data_root, WinboxPaths,
};
use ultima_winbox::dosdevices::sync_wine_dosdevices;
use ultima_winbox::policy::{default_policy_store_path, load_policy_for_slug};
use ultima_winbox::programs::{self, Program};

/// Runs inside the box and starts Wine there.
const INSIDE: &str = "/usr/libexec/ultima/ultima-windows-run";
const NEW_ENTRIES_EVERY: Duration = Duration::from_secs(3);

fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|w| (*w).to_string()).collect()
}

fn exec_command(argv: &[String]) -> ExitCode {
    let Some((prog, rest)) = argv.split_first() else {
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
        match Command::new(prog).args(rest).status() {
            Ok(s) if s.success() => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        }
    }
}

/// One Windows program and the box around it.
struct Winbox {
    slug: String,
    root: PathBuf,
    policy: AppPermissionPolicy,
    paths: WinboxPaths,
}

impl Winbox {
    fn new(raw_slug: &str) -> Self {
        let mut paths = WinboxPaths::from_env();
        // The folder has another name in other languages.
        if let Some(documents) = dirs::document_dir() {
            paths.shared_dir = documents.join("Windows apps");
        }
        let slug = sanitize_winapp_slug(raw_slug);
        let policy = load_policy_for_slug(&default_policy_store_path(), &slug);
        Self { root: winapp_data_root(&paths.xdg_data_home, &slug), slug, policy, paths }
    }

    /// The whole command line. `suffix` keeps two starts of the same program apart.
    fn command(&self, inner: &[String], installer: Option<&Path>, suffix: &str) -> io::Result<Vec<String>> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.paths.shared_dir)?;
        programs::prepare_prefix(&self.root)?;
        let (mut args, drives) = build_winbox_bwrap_args(&self.slug, &self.policy, &self.paths, installer, inner);
        for folder in programs::from_windows(&self.root) {
            if !folder.from.is_dir() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "The disk with Windows is not there. This program is still on it."));
            }
            // Right after the folder of the box itself, which it lies in.
            let at = args.iter().position(|a| a == "WINEPREFIX").map_or(0, |n| n + 2);
            let bind = ["--ro-bind".to_string(), folder.from.to_string_lossy().into(), folder.to.to_string_lossy().into()];
            args.splice(at..at, bind);
        }
        sync_wine_dosdevices(&programs::prefix_dir(&self.root).join("dosdevices"), &drives, installer.is_some())?;
        Ok(build_systemd_scoped_winbox_args(&format!("app-ultima-bottle-{}{suffix}.scope", self.slug), &args))
    }

    fn is_open(&self) -> bool {
        Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", &format!("app-ultima-bottle-{}.scope", self.slug)])
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Two boxes must not use the same files at once, so a program that is open opens the next one too.
    fn open_in_running(&self, what: &str) -> io::Result<()> {
        let mut open = fs::OpenOptions::new();
        open.write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.custom_flags(0o4000); // O_NONBLOCK: an error instead of waiting if nobody listens
        }
        writeln!(open.open(self.root.join("open"))?, "{what}")
    }

    fn publish(&self, found: &[Program]) {
        if let Err(e) = programs::publish(&self.root, &self.paths.xdg_data_home, &self.slug, found) {
            tracing::warn!("menu entries of {}: {e}", self.slug);
        }
    }

    /// Run the installer to its end. Menu entries appear as soon as it has made them: many offer to
    /// open the new program at once, and that may stay open for hours.
    fn install(&self, file: &Path, name: &str, run_once: bool) -> Result<Vec<Program>, String> {
        if self.is_open() {
            return Err("This program is open. Close it first.".into());
        }
        let file_name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let before = programs::installed(&self.root, &self.slug);
        let argv = self.command(&words(&[INSIDE, "install", &file_name]), Some(file), "").map_err(|e| format!("The PC could not make room for it: {e}"))?;
        let mut child = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("Windows programs cannot be started: {e}"))?;
        let mut shown = before.clone();
        let mut looks = 0u32;
        let mut told = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => return Err(e.to_string()),
            }
            std::thread::sleep(Duration::from_millis(500));
            looks += 1;
            if !run_once && Duration::from_millis(500) * looks >= NEW_ENTRIES_EVERY {
                looks = 0;
                let now = programs::installed(&self.root, &self.slug);
                if now != shown && now.iter().any(|p| p.windows_path.ends_with(".lnk")) {
                    self.publish(&now);
                    shown = now;
                } else if shown != before && !told {
                    // Nothing new since the last look: it is installed, even if its window stays open.
                    told = true;
                    tell(&Ok(shown.clone()));
                }
            }
        };
        if run_once {
            return Ok(Vec::new());
        }
        let mut found = programs::installed(&self.root, &self.slug);
        if found.is_empty() {
            if programs::is_installer(file) {
                return Err(if status.success() { "Nothing was installed.".into() } else { "The installer stopped without installing anything.".into() });
            }
            let mut kept = programs::keep_portable(&self.root, file, name).map_err(|e| format!("The program could not be kept: {e}"))?;
            kept.icon = self.picture_of(&kept.windows_path);
            found.push(kept);
        }
        self.publish(&found);
        Ok(found)
    }

    /// The picture inside a program without an installer.
    fn picture_of(&self, windows_path: &str) -> Option<String> {
        let name = format!("ultima-winapp-{}", self.slug);
        let folder = self.root.join("icons/hicolor/48x48/apps");
        fs::create_dir_all(&folder).ok()?;
        let file = folder.join(format!("{name}.png"));
        let argv = self.command(&words(&[INSIDE, "icon", windows_path, &file.to_string_lossy()]), None, "-icon").ok()?;
        Command::new("timeout").arg("60").args(&argv).stdout(Stdio::null()).status().ok()?;
        fs::metadata(&file).is_ok_and(|m| m.len() > 0).then_some(name)
    }
}

/// The first start of a program that `ultima-port` has taken along from Windows.
fn adopt(raw_slug: &str) -> Result<Vec<Program>, String> {
    let winbox = Winbox::new(raw_slug);
    let mut found = programs::load(&winbox.root);
    if found.is_empty() {
        return Err("There is nothing to set up.".into());
    }
    let argv = winbox.command(&words(&[INSIDE, "adopt"]), None, "").map_err(|e| e.to_string())?;
    let status = Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::null()).status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Its settings could not be taken along.".into());
    }
    // One picture is enough: further entries mostly open the same program.
    found[0].icon = winbox.picture_of(&found[0].windows_path.clone());
    let picture = found[0].icon.clone();
    found.iter_mut().for_each(|p| p.icon = picture.clone());
    winbox.publish(&found);
    Ok(found)
}

fn install(args: &[String]) -> Result<Vec<Program>, String> {
    let (Some(raw_slug), Some(file)) = (args.get(1), args.get(2)) else {
        return Err("Usage: ultima-winbox install-exe <slug> <file> [--name <name>] [--run-once] [--network]".into());
    };
    let file = fs::canonicalize(file).map_err(|e| format!("The file cannot be read: {e}"))?;
    let name = parse_flag_value(args, "--name").unwrap_or_else(|| raw_slug.clone());
    let run_once = args.iter().any(|a| a == "--run-once");
    let mut winbox = Winbox::new(&if run_once { format!("{raw_slug}-once-{}", std::process::id()) } else { raw_slug.clone() });
    if args.iter().any(|a| a == "--network") {
        winbox.policy.network_enabled = true;
        winbox.policy.network_never = false;
        if !run_once {
            // Settings shows and keeps it.
            let rules = serde_json::to_string(&winbox.policy).unwrap_or_default();
            let _ = Command::new("busctl")
                .args(["--user", "--quiet", "call", "org.ultima.Secpak", "/org/ultima/Secpak", "org.ultima.Secpak", "ApplyPolicyJson", "ss", "", &rules])
                .status();
        }
    }
    let is_new = !winbox.root.exists();
    let result = winbox.install(&file, &name, run_once);
    if run_once || (is_new && result.is_err()) {
        let _ = fs::remove_dir_all(&winbox.root);
    }
    result
}

/// For the window that waits for it. It may be closed already.
fn tell(result: &Result<Vec<Program>, String>) {
    let line = match result {
        Ok(found) => serde_json::json!({"ok": true, "programs": found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()}),
        Err(message) => serde_json::json!({"ok": false, "message": message}),
    };
    let _ = writeln!(io::stdout(), "{line}");
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_winbox=info")
        .with_writer(io::stderr)
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("install-exe") => {
            let result = install(&args);
            tell(&result);
            if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some("adopt") if args.len() > 1 => {
            let result = adopt(&args[1]);
            tell(&result);
            if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        Some(sub @ ("run" | "print-args")) if args.len() > 1 => {
            let winbox = Winbox::new(&args[1]);
            let n: usize = parse_flag_value(&args, "--program").and_then(|v| v.parse().ok()).unwrap_or(0);
            let what = parse_flag_value(&args, "--exe").or_else(|| programs::load(&winbox.root).get(n).map(|p| p.windows_path.clone()));
            let Some(what) = what else {
                eprintln!("ultima-winbox: there is nothing to start in '{}'", winbox.slug);
                return ExitCode::FAILURE;
            };
            if sub == "run" && winbox.is_open() && winbox.open_in_running(&what).is_ok() {
                return ExitCode::SUCCESS;
            }
            match winbox.command(&words(&[INSIDE, "run", &what]), None, "") {
                Ok(argv) if sub == "print-args" => {
                    println!("{}", serde_json::to_string_pretty(&argv).unwrap_or_default());
                    ExitCode::SUCCESS
                }
                Ok(argv) => exec_command(&argv),
                Err(e) => {
                    eprintln!("ultima-winbox: {e}");
                    // From the start menu nobody sees the line above.
                    if sub == "run" {
                        let name = programs::load(&winbox.root).first().map(|p| p.name.clone()).unwrap_or_default();
                        let _ = Command::new("notify-send").args(["--app-name=Windows programs", &format!("{name} cannot be opened"), &e.to_string()]).status();
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Some("umu") => {
            let game_id = parse_flag_value(&args, "--game-id").unwrap_or_else(|| "game".into());
            let games_dir = parse_flag_value(&args, "--games-dir").unwrap_or_else(|| "~/Games".into());
            let Some(exe) = parse_flag_value(&args, "--exe") else {
                eprintln!("Usage: ultima-winbox umu --game-id <id> --games-dir <dir> --exe <exe>");
                return ExitCode::FAILURE;
            };
            let paths = WinboxPaths::from_env();
            let bwrap_args = build_umu_bwrap_args(&game_id, &exe, &games_dir, &paths);
            let scope = format!("app-ultima-umu-{}.scope", sanitize_winapp_slug(&game_id));
            exec_command(&build_systemd_scoped_winbox_args(&scope, &bwrap_args))
        }
        _ => {
            eprintln!("Usage: ultima-winbox <run|install-exe|adopt|umu|print-args> ...");
            ExitCode::FAILURE
        }
    }
}
