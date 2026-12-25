//! Runs the commands the core crate builds, and composes them into the app's operations.
//! Everything here blocks; the UI calls it through `blocking()`.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use ultima_backup_core::bootc::{self, BootcStatus};
use ultima_backup_core::borg::{self, BorgOutcome, BorgRepo, CreateSummary, RepoListing};
use ultima_backup_core::command::{CommandOutput, CommandSpec};
use ultima_backup_core::config::{self, BackupConfig};
use ultima_backup_core::drives::{self, Drive};
use ultima_backup_core::factory_reset::{self, FactoryResetState};
use ultima_backup_core::format::human_bytes;
use ultima_backup_core::greenboot::{self, GreenbootStatus};
use ultima_backup_core::privileged::{self, HelperVerb};

/// Runs a spec. `stdin_data` is written to the process's stdin (used only for the
/// passphrase given to `secret-tool store`); otherwise stdin is /dev/null so nothing
/// can wait for a prompt.
pub fn run(spec: &CommandSpec, stdin_data: Option<&str>) -> CommandOutput {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    if let Some(dir) = &spec.cwd {
        cmd.current_dir(dir);
    }
    tracing::info!("running {}", spec.display());
    // A backup, or an update with the administrator's rights, can take hours.
    let _awake = matches!(spec.program.as_str(), "borg" | "pkexec").then(|| crate::awake::Awake::new("Backup is working"));
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return CommandOutput::failed_to_start(format!("{}: {e}", spec.program)),
    };
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(data.as_bytes());
        }
    }
    match child.wait_with_output() {
        Ok(o) => CommandOutput {
            code: o.status.code(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => CommandOutput::failed_to_start(format!("{}: {e}", spec.program)),
    }
}

/// Runs blocking work off the UI thread.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.await.expect("worker thread ended without a result")
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}

fn config_file() -> PathBuf {
    config::config_path(std::env::var("XDG_CONFIG_HOME").ok().as_deref(), &home_dir())
}

pub fn load_config() -> BackupConfig {
    std::fs::read_to_string(config_file())
        .map(|raw| config::parse_config(&raw))
        .unwrap_or_default()
}

pub fn save_config(cfg: &BackupConfig) {
    let path = config_file();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(&path, config::serialize_config(cfg)) {
        tracing::warn!("could not save {}: {e}", path.display());
    }
}

/// Everything the UI shows about the system, read in one go.
#[derive(Debug, Clone)]
pub struct SystemSnapshot {
    pub drives: Vec<Drive>,
    pub rollback: Result<BootcStatus, String>,
    pub greenboot: GreenbootStatus,
    pub reset: FactoryResetState,
    /// The configured backup drive is mounted and holds a borg repository.
    pub repo_present: bool,
}

impl SystemSnapshot {
    pub fn backup_drive(&self, cfg: &BackupConfig) -> Option<&Drive> {
        drives::find_by_uuid(&self.drives, cfg.drive_uuid()?)
    }
}

pub fn read_rollback_points() -> Result<BootcStatus, String> {
    let out = run(&bootc::status_command(), None);
    if out.success() {
        if let Ok(s) = bootc::parse_bootc_status(&out.stdout) {
            return Ok(s);
        }
    }
    // bootc may refuse to run without root; rpm-ostree answers over D-Bus.
    let fallback = run(&bootc::rpm_ostree_status_command(), None);
    if fallback.success() {
        bootc::parse_rpm_ostree_status(&fallback.stdout)
    } else {
        tracing::warn!("no rollback points: {}", out.error_summary(1));
        Err("Earlier versions are kept on an installed ProtOS, not on the live USB.".into())
    }
}

pub fn load_system(cfg: &BackupConfig) -> SystemSnapshot {
    let lsblk = run(&drives::lsblk_command(), None);
    let all = drives::parse_lsblk(&lsblk.stdout).unwrap_or_default();
    let greenboot = {
        let out = run(&greenboot::status_command(), None);
        if out.code.is_some() {
            greenboot::parse_show(&out.stdout)
        } else {
            GreenbootStatus::Unknown
        }
    };
    let reset = factory_reset::parse_status(&run(&factory_reset::status_command(), None));
    let repo_present = cfg
        .drive_uuid()
        .and_then(|u| drives::find_by_uuid(&all, u))
        .and_then(|d| d.mountpoint.clone())
        .map(|m| {
            PathBuf::from(config::repo_location(&m, cfg.repo_dir()))
                .join("config")
                .is_file()
        })
        .unwrap_or(false);
    SystemSnapshot {
        drives: all,
        rollback: read_rollback_points(),
        greenboot,
        reset,
        repo_present,
    }
}

fn repo_for(cfg: &BackupConfig, drive: &Drive) -> Result<BorgRepo, String> {
    let mount = drive
        .mountpoint
        .as_deref()
        .ok_or_else(|| format!("{} is not connected.", drive.display_name()))?;
    let uuid = cfg
        .drive_uuid()
        .ok_or_else(|| "No backup drive is chosen.".to_string())?;
    Ok(BorgRepo::new(
        config::repo_location(mount, cfg.repo_dir()),
        borg::passcommand(uuid),
    ))
}

pub fn list_archives(cfg: &BackupConfig, drive: &Drive) -> Result<RepoListing, String> {
    let repo = repo_for(cfg, drive)?;
    let out = run(&borg::list_command(&repo), None);
    if out.success() {
        borg::parse_list(&out.stdout)
    } else if borg::is_passphrase_error(&out) {
        Err(PASSPHRASE_NEEDED.to_string())
    } else {
        Err(out.error_summary(2))
    }
}

pub const PASSPHRASE_NEEDED: &str = "Enter this drive's backup password to unlock it.";

/// Creates the encrypted repository (or unlocks an existing one) with `passphrase`,
/// which goes into the login keyring.
pub fn set_up_repo(cfg: &BackupConfig, drive: &Drive, passphrase: &str) -> Result<String, String> {
    let repo = repo_for(cfg, drive)?;
    let uuid = cfg.drive_uuid().unwrap_or_default();
    let store = borg::secret_store_command(uuid, &drive.display_name())
        .ok_or_else(|| "This drive has no usable ID.".to_string())?;
    std::fs::create_dir_all(&repo.location).map_err(|_| {
        format!("ProtOS may not save files on {}. Format it in Disks, or use another drive.", drive.display_name())
    })?;
    let out = run(&store, Some(passphrase));
    if !out.success() {
        return Err(format!(
            "Could not save the password in your keyring: {}",
            out.error_summary(1)
        ));
    }
    let exists = PathBuf::from(&repo.location).join("config").is_file();
    let check = if exists {
        run(&borg::list_command(&repo), None)
    } else {
        run(&borg::init_command(&repo), None)
    };
    if check.success() {
        Ok(if exists {
            format!("Unlocked the backups on {}.", drive.display_name())
        } else {
            format!("{} is ready for encrypted backups.", drive.display_name())
        })
    } else {
        if let Some(clear) = borg::secret_clear_command(uuid) {
            run(&clear, None);
        }
        Err(if borg::is_passphrase_error(&check) {
            "That password doesn't unlock this drive.".to_string()
        } else {
            check.error_summary(2)
        })
    }
}

fn backup_once(cfg: &BackupConfig, drive: &Drive) -> Result<CreateSummary, String> {
    let repo = repo_for(cfg, drive)?;
    let home = home_dir();
    let out = run(
        &borg::create_command(&repo, &cfg.sources(&home), &cfg.excludes(&home)),
        None,
    );
    if borg::classify(&out) == BorgOutcome::Error {
        return Err(if borg::is_passphrase_error(&out) {
            PASSPHRASE_NEEDED.to_string()
        } else {
            out.error_summary(2)
        });
    }
    let summary = borg::parse_create(&out.stdout).unwrap_or_default();
    for spec in [borg::prune_command(&repo, cfg.retention), borg::compact_command(&repo)] {
        let o = run(&spec, None);
        if borg::classify(&o) == BorgOutcome::Error {
            tracing::warn!("{} failed: {}", spec.display(), o.error_summary(2));
        }
    }
    Ok(summary)
}

/// One backup: create, then prune and compact. Updates and saves `cfg`.
pub fn run_backup(cfg: &mut BackupConfig, drive: &Drive) -> Result<CreateSummary, String> {
    let result = backup_once(cfg, drive);
    match &result {
        Ok(s) => {
            cfg.last_success_unix = Some(now_unix());
            cfg.last_summary = Some(format!(
                "{} new · {} files",
                human_bytes(s.deduplicated_size),
                s.nfiles
            ));
            cfg.last_error = None;
        }
        Err(e) => cfg.last_error = Some(e.clone()),
    }
    save_config(cfg);
    result
}

fn browse_root() -> PathBuf {
    let base = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(base).join("ultima-backup")
}

/// Mounts an archive (the newest if `archive` is `None`) read-only and opens it in Files.
pub fn browse_archive(cfg: &BackupConfig, drive: &Drive, archive: Option<String>) -> Result<String, String> {
    let repo = repo_for(cfg, drive)?;
    let name = match archive {
        Some(a) => a,
        None => list_archives(cfg, drive)?
            .latest()
            .map(|a| a.name.clone())
            .ok_or_else(|| "There are no backups on this drive yet.".to_string())?,
    };
    let mountpoint = browse_root().join("restore");
    let mp = mountpoint.to_string_lossy().into_owned();
    // Unmount anything left from an earlier browse; ignore "not mounted".
    run(&borg::umount_command(&mp), None);
    std::fs::create_dir_all(&mountpoint).map_err(|e| format!("Could not create {mp}: {e}"))?;
    let out = run(&borg::mount_command(&repo, &name, &mp), None);
    if !out.success() {
        return Err(format!("Could not open the backup: {}", out.error_summary(2)));
    }
    // A backup keeps the whole way to each file. Start in the person's own folder.
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let shown = [std::fs::canonicalize(&home).unwrap_or_default(), home]
        .iter()
        .filter_map(|h| h.strip_prefix("/").ok())
        .map(|h| mountpoint.join(h))
        .find(|d| d.is_dir())
        .unwrap_or_else(|| mountpoint.clone());
    run(&CommandSpec::new("xdg-open").arg(shown.to_string_lossy().into_owned()), None);
    Ok(mp)
}

pub fn close_browse(mountpoint: &str) {
    run(&borg::umount_command(mountpoint), None);
}

pub fn mount_drive(device: &str) -> Result<(), String> {
    let spec = drives::udisks_mount_command(device).ok_or_else(|| "Not a drive.".to_string())?;
    let out = run(&spec, None);
    if out.success() {
        Ok(())
    } else {
        Err(out.error_summary(1))
    }
}

/// Runs a root action through pkexec + the helper. Shows the polkit prompt.
pub fn run_privileged(verb: HelperVerb) -> Result<(), String> {
    let out = run(&privileged::pkexec_command(verb), None);
    if out.success() {
        Ok(())
    } else {
        Err(privileged::describe_failure(&out))
    }
}

pub fn reboot() -> Result<(), String> {
    let out = run(&factory_reset::reboot_command(), None);
    if out.success() {
        Ok(())
    } else {
        Err(out.error_summary(1))
    }
}

/// `ultima-backup --scheduled`, run by `ultima-backup-auto.{timer,path}`: back up if a
/// backup is due and the drive is plugged in. Quiet otherwise.
pub fn run_scheduled() -> i32 {
    let mut cfg = load_config();
    let Some(uuid) = cfg.drive_uuid().map(str::to_string) else {
        return 0;
    };
    if !cfg.is_due(now_unix()) {
        return 0;
    }
    let all = drives::parse_lsblk(&run(&drives::lsblk_command(), None).stdout).unwrap_or_default();
    let Some(mut drive) = drives::find_by_uuid(&all, &uuid).cloned() else {
        return 0;
    };
    if drive.mountpoint.is_none() {
        if mount_drive(&drive.device).is_err() {
            return 0;
        }
        let again = drives::parse_lsblk(&run(&drives::lsblk_command(), None).stdout).unwrap_or_default();
        match drives::find_by_uuid(&again, &uuid) {
            Some(d) if d.mountpoint.is_some() => drive = d.clone(),
            _ => return 0,
        }
    }
    let repo_ok = drive
        .mountpoint
        .as_deref()
        .map(|m| PathBuf::from(config::repo_location(m, cfg.repo_dir())).join("config").is_file())
        .unwrap_or(false);
    if !repo_ok {
        return 0;
    }
    let name = drive.display_name();
    match run_backup(&mut cfg, &drive) {
        Ok(s) => {
            notify(
                "Backup finished",
                &format!("Your files are backed up to {name} ({} new).", human_bytes(s.deduplicated_size)),
            );
            0
        }
        Err(e) => {
            notify("Backup didn't finish", &format!("{name}: {e}"));
            1
        }
    }
}

fn notify(summary: &str, body: &str) {
    let summary = summary.to_string();
    let body = body.to_string();
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(_) => return,
    };
    rt.block_on(async move {
        let Ok(conn) = zbus::Connection::session().await else {
            return;
        };
        let hints: std::collections::HashMap<&str, zbus::zvariant::Value<'_>> = Default::default();
        let actions: Vec<&str> = Vec::new();
        let _ = conn
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    ultima_backup_core::APP_NAME,
                    0u32,
                    ultima_backup_core::APP_ID,
                    summary.as_str(),
                    body.as_str(),
                    actions,
                    hints,
                    -1i32,
                ),
            )
            .await;
    });
}
