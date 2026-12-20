//! BorgBackup (1.2 / 1.4 CLI) command builders and JSON parsers.
//!
//! The repository lives on the USB drive at `<mountpoint>/<repo_dir>` and is encrypted
//! with `repokey-blake2`. The passphrase never appears on a command line or in the
//! environment: borg reads it through `BORG_PASSCOMMAND`, which looks it up in the
//! user's login keyring (Secret Service) with `secret-tool`.

use crate::command::{CommandOutput, CommandSpec};
use serde::{Deserialize, Serialize};

pub const BORG: &str = "borg";
pub const SECRET_TOOL: &str = "secret-tool";
/// Every archive Ultima creates starts with this, so prune never touches anything else.
pub const ARCHIVE_PREFIX: &str = "ultima-";
/// Borg expands the placeholders itself.
pub const ARCHIVE_NAME_TEMPLATE: &str = "ultima-{hostname}-{now:%Y-%m-%dT%H:%M:%S}";
pub const ENCRYPTION_MODE: &str = "repokey-blake2";
pub const COMPRESSION: &str = "zstd,3";
/// Secret Service attribute `service` for stored passphrases.
pub const SECRET_SERVICE_ATTR: &str = "org.ultima.Backup";

/// A borg repository plus how borg gets its passphrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorgRepo {
    pub location: String,
    pub passcommand: Option<String>,
}

impl BorgRepo {
    pub fn new(location: impl Into<String>, passcommand: Option<String>) -> Self {
        Self {
            location: location.into(),
            passcommand,
        }
    }

    fn archive(&self, name: &str) -> String {
        format!("{}::{}", self.location, name)
    }
}

/// How many archives prune keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            daily: 7,
            weekly: 4,
            monthly: 6,
        }
    }
}

fn base(repo: &BorgRepo) -> CommandSpec {
    let mut spec = CommandSpec::new(BORG)
        // The drive's mount path can change between machines (/run/media/<user>/<label>).
        .env("BORG_RELOCATED_REPO_ACCESS_IS_OK", "yes")
        // Never silently accept an unencrypted repository.
        .env("BORG_UNKNOWN_UNENCRYPTED_REPO_ACCESS_IS_OK", "no")
        // Fail instead of prompting: there is no terminal.
        .env("BORG_DISPLAY_PASSPHRASE", "no")
        .env("BORG_CHECK_I_KNOW_WHAT_I_AM_DOING", "NO")
        .env("BORG_DELETE_I_KNOW_WHAT_I_AM_DOING", "NO");
    if let Some(cmd) = &repo.passcommand {
        spec = spec.env("BORG_PASSCOMMAND", cmd.clone());
    }
    spec
}

/// The `BORG_PASSCOMMAND` that reads the passphrase for `repo_id` from the keyring.
/// `None` if `repo_id` is not a safe token.
pub fn passcommand(repo_id: &str) -> Option<String> {
    crate::is_safe_token(repo_id).then(|| {
        format!("{SECRET_TOOL} lookup service {SECRET_SERVICE_ATTR} repo {repo_id}")
    })
}

/// Stores a passphrase in the keyring. The passphrase goes on the process's stdin.
pub fn secret_store_command(repo_id: &str, drive_name: &str) -> Option<CommandSpec> {
    crate::is_safe_token(repo_id).then(|| {
        CommandSpec::new(SECRET_TOOL).args([
            "store".to_string(),
            format!("--label=Ultima Backup password ({drive_name})"),
            "service".to_string(),
            SECRET_SERVICE_ATTR.to_string(),
            "repo".to_string(),
            repo_id.to_string(),
        ])
    })
}

/// Forgets a stored passphrase (used when the one typed turns out to be wrong).
pub fn secret_clear_command(repo_id: &str) -> Option<CommandSpec> {
    crate::is_safe_token(repo_id).then(|| {
        CommandSpec::new(SECRET_TOOL).args(["clear", "service", SECRET_SERVICE_ATTR, "repo", repo_id])
    })
}

/// `borg init`: creates a new encrypted repository.
pub fn init_command(repo: &BorgRepo) -> CommandSpec {
    base(repo)
        .arg("init")
        .arg(format!("--encryption={ENCRYPTION_MODE}"))
        .arg("--make-parent-dirs")
        .arg(&repo.location)
}

/// `borg create`: one new archive of `sources`, skipping `excludes` (fnmatch patterns).
pub fn create_command(repo: &BorgRepo, sources: &[String], excludes: &[String]) -> CommandSpec {
    let mut spec = base(repo)
        .arg("create")
        .arg("--json")
        .arg("--compression")
        .arg(COMPRESSION)
        // Skip folders tagged with CACHEDIR.TAG, and never wander into other mounts
        // (the backup drive itself, FUSE mounts of old archives, network shares).
        .arg("--exclude-caches")
        .arg("--one-file-system");
    for pattern in excludes {
        spec = spec.arg("--exclude").arg(pattern);
    }
    spec = spec.arg(repo.archive(ARCHIVE_NAME_TEMPLATE));
    spec.args(sources.iter().cloned())
}

/// `borg prune`: thins out old Ultima archives only.
pub fn prune_command(repo: &BorgRepo, keep: Retention) -> CommandSpec {
    base(repo).args([
        "prune".to_string(),
        "--glob-archives".to_string(),
        format!("{ARCHIVE_PREFIX}*"),
        "--keep-daily".to_string(),
        keep.daily.to_string(),
        "--keep-weekly".to_string(),
        keep.weekly.to_string(),
        "--keep-monthly".to_string(),
        keep.monthly.to_string(),
        repo.location.clone(),
    ])
}

/// `borg compact`: frees the space prune released (borg 1.2+).
pub fn compact_command(repo: &BorgRepo) -> CommandSpec {
    base(repo).arg("compact").arg(&repo.location)
}

/// `borg list --json`: the archives in the repository.
pub fn list_command(repo: &BorgRepo) -> CommandSpec {
    base(repo).arg("list").arg("--json").arg(&repo.location)
}

/// `borg mount`: shows one archive read-only as a folder (needs FUSE).
pub fn mount_command(repo: &BorgRepo, archive: &str, mountpoint: &str) -> CommandSpec {
    base(repo).arg("mount").arg(repo.archive(archive)).arg(mountpoint)
}

/// `borg umount`.
pub fn umount_command(mountpoint: &str) -> CommandSpec {
    CommandSpec::new(BORG).arg("umount").arg(mountpoint)
}

/// The result class of a borg run (legacy exit codes: 0 ok, 1 warning, 2+ error).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorgOutcome {
    Success,
    /// The archive was written, but borg warned (e.g. a file changed while it was read).
    Warning,
    Error,
}

pub fn classify(output: &CommandOutput) -> BorgOutcome {
    match output.code {
        Some(0) => BorgOutcome::Success,
        Some(1) => BorgOutcome::Warning,
        // borg 1.4 "modern" exit codes put warnings at 100..=127.
        Some(code) if (100..=127).contains(&code) => BorgOutcome::Warning,
        _ => BorgOutcome::Error,
    }
}

/// True if a failed borg run looks like a missing or wrong passphrase.
pub fn is_passphrase_error(output: &CommandOutput) -> bool {
    let text = format!("{}\n{}", output.stderr, output.stdout).to_lowercase();
    text.contains("passphrase") || text.contains("passcommand")
}

/// One archive in a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Archive {
    pub name: String,
    pub id: String,
    /// Local time as borg prints it, e.g. `2026-12-14T10:00:03.000000`.
    pub time: String,
}

/// What `borg list --json` says about a repository.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct RepoListing {
    /// Oldest first, as borg lists them.
    pub archives: Vec<Archive>,
    pub encryption_mode: Option<String>,
}

impl RepoListing {
    pub fn latest(&self) -> Option<&Archive> {
        self.archives.last()
    }
}

#[derive(Deserialize)]
struct ListJson {
    #[serde(default)]
    archives: Vec<ArchiveJson>,
    #[serde(default)]
    encryption: Option<EncryptionJson>,
}

#[derive(Deserialize)]
struct ArchiveJson {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    archive: Option<String>,
    #[serde(default)]
    id: String,
    #[serde(default)]
    time: Option<String>,
    #[serde(default)]
    start: Option<String>,
}

#[derive(Deserialize)]
struct EncryptionJson {
    #[serde(default)]
    mode: Option<String>,
}

pub fn parse_list(json: &str) -> Result<RepoListing, String> {
    let parsed: ListJson =
        serde_json::from_str(json).map_err(|e| format!("unexpected borg list output: {e}"))?;
    Ok(RepoListing {
        archives: parsed
            .archives
            .into_iter()
            .filter_map(|a| {
                let name = a.name.or(a.archive)?;
                Some(Archive {
                    name,
                    id: a.id,
                    time: a.time.or(a.start).unwrap_or_default(),
                })
            })
            .collect(),
        encryption_mode: parsed.encryption.and_then(|e| e.mode),
    })
}

/// What `borg create --json` reports about the new archive.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct CreateSummary {
    pub name: String,
    pub original_size: u64,
    pub deduplicated_size: u64,
    pub nfiles: u64,
    pub duration_secs: f64,
}

#[derive(Deserialize)]
struct CreateJson {
    archive: CreateArchiveJson,
}

#[derive(Deserialize)]
struct CreateArchiveJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    stats: CreateStatsJson,
}

#[derive(Deserialize, Default)]
struct CreateStatsJson {
    #[serde(default)]
    original_size: u64,
    #[serde(default)]
    deduplicated_size: u64,
    #[serde(default)]
    nfiles: u64,
}

pub fn parse_create(json: &str) -> Result<CreateSummary, String> {
    let parsed: CreateJson =
        serde_json::from_str(json).map_err(|e| format!("unexpected borg create output: {e}"))?;
    Ok(CreateSummary {
        name: parsed.archive.name,
        original_size: parsed.archive.stats.original_size,
        deduplicated_size: parsed.archive.stats.deduplicated_size,
        nfiles: parsed.archive.stats.nfiles,
        duration_secs: parsed.archive.duration,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> BorgRepo {
        BorgRepo::new(
            "/run/media/me/Backup_SSD/UltimaBackup",
            passcommand("1A2B-3C4D"),
        )
    }

    #[test]
    fn passcommand_uses_keyring_and_rejects_unsafe_ids() {
        assert_eq!(
            passcommand("1A2B-3C4D").as_deref(),
            Some("secret-tool lookup service org.ultima.Backup repo 1A2B-3C4D")
        );
        assert_eq!(passcommand("x; rm -rf ~"), None);
        assert!(secret_store_command("bad id", "x").is_none());
        let store = secret_store_command("1A2B-3C4D", "Backup_SSD").unwrap();
        assert_eq!(store.program, "secret-tool");
        assert_eq!(
            store.args,
            [
                "store",
                "--label=Ultima Backup password (Backup_SSD)",
                "service",
                "org.ultima.Backup",
                "repo",
                "1A2B-3C4D"
            ]
        );
        let clear = secret_clear_command("1A2B-3C4D").unwrap();
        assert_eq!(clear.args[0], "clear");
    }

    #[test]
    fn passphrase_never_on_command_line() {
        let r = repo();
        for spec in [
            init_command(&r),
            create_command(&r, &["/var/home/me".into()], &[]),
            list_command(&r),
            prune_command(&r, Retention::default()),
            compact_command(&r),
        ] {
            assert_eq!(spec.program, "borg");
            assert_eq!(
                spec.env_value("BORG_PASSCOMMAND"),
                Some("secret-tool lookup service org.ultima.Backup repo 1A2B-3C4D")
            );
            assert_eq!(spec.env_value("BORG_PASSPHRASE"), None);
            assert_eq!(spec.env_value("BORG_UNKNOWN_UNENCRYPTED_REPO_ACCESS_IS_OK"), Some("no"));
        }
    }

    #[test]
    fn init_is_encrypted() {
        let spec = init_command(&repo());
        assert_eq!(
            spec.args,
            [
                "init",
                "--encryption=repokey-blake2",
                "--make-parent-dirs",
                "/run/media/me/Backup_SSD/UltimaBackup"
            ]
        );
    }

    #[test]
    fn create_puts_options_before_positionals() {
        let spec = create_command(
            &repo(),
            &["/var/home/me".into()],
            &["/var/home/me/.cache".into(), "/var/home/me/.var/app/*/cache".into()],
        );
        assert_eq!(
            spec.args,
            [
                "create",
                "--json",
                "--compression",
                "zstd,3",
                "--exclude-caches",
                "--one-file-system",
                "--exclude",
                "/var/home/me/.cache",
                "--exclude",
                "/var/home/me/.var/app/*/cache",
                "/run/media/me/Backup_SSD/UltimaBackup::ultima-{hostname}-{now:%Y-%m-%dT%H:%M:%S}",
                "/var/home/me",
            ]
        );
    }

    #[test]
    fn prune_only_touches_ultima_archives() {
        let spec = prune_command(&repo(), Retention::default());
        assert_eq!(
            spec.args,
            [
                "prune",
                "--glob-archives",
                "ultima-*",
                "--keep-daily",
                "7",
                "--keep-weekly",
                "4",
                "--keep-monthly",
                "6",
                "/run/media/me/Backup_SSD/UltimaBackup"
            ]
        );
        assert!(!spec.args.iter().any(|a| a == "delete"));
    }

    #[test]
    fn mount_and_list() {
        let r = repo();
        assert_eq!(
            mount_command(&r, "ultima-pc-2026-12-14T10:00:00", "/run/user/1000/ultima-backup/x").args,
            [
                "mount",
                "/run/media/me/Backup_SSD/UltimaBackup::ultima-pc-2026-12-14T10:00:00",
                "/run/user/1000/ultima-backup/x"
            ]
        );
        assert_eq!(umount_command("/m").args, ["umount", "/m"]);
        assert_eq!(list_command(&r).args, ["list", "--json", "/run/media/me/Backup_SSD/UltimaBackup"]);
    }

    #[test]
    fn exit_classes() {
        let out = |code| CommandOutput {
            code,
            ..Default::default()
        };
        assert_eq!(classify(&out(Some(0))), BorgOutcome::Success);
        assert_eq!(classify(&out(Some(1))), BorgOutcome::Warning);
        assert_eq!(classify(&out(Some(107))), BorgOutcome::Warning);
        assert_eq!(classify(&out(Some(2))), BorgOutcome::Error);
        assert_eq!(classify(&out(None)), BorgOutcome::Error);
    }

    #[test]
    fn detects_passphrase_errors() {
        let out = CommandOutput {
            code: Some(2),
            stdout: String::new(),
            stderr: "passphrase supplied in BORG_PASSPHRASE, by BORG_PASSCOMMAND or via BORG_PASSPHRASE_FD is incorrect.".into(),
        };
        assert!(is_passphrase_error(&out));
        let other = CommandOutput {
            code: Some(2),
            stdout: String::new(),
            stderr: "Repository /x does not exist.".into(),
        };
        assert!(!is_passphrase_error(&other));
    }

    #[test]
    fn parses_list() {
        let json = r#"{
            "archives": [
                {"archive": "ultima-pc-2026-12-13T10:00:00", "barchive": "x", "id": "aa11",
                 "name": "ultima-pc-2026-12-13T10:00:00", "start": "2026-12-13T10:00:00.000000",
                 "time": "2026-12-13T10:00:00.000000"},
                {"name": "ultima-pc-2026-12-14T10:00:00", "id": "bb22", "start": "2026-12-14T10:00:03.000000"}
            ],
            "encryption": {"mode": "repokey-blake2"},
            "repository": {"id": "r", "last_modified": "2026-12-14T10:05:00.000000", "location": "/x"}
        }"#;
        let listing = parse_list(json).unwrap();
        assert_eq!(listing.archives.len(), 2);
        assert_eq!(listing.encryption_mode.as_deref(), Some("repokey-blake2"));
        let latest = listing.latest().unwrap();
        assert_eq!(latest.name, "ultima-pc-2026-12-14T10:00:00");
        assert_eq!(latest.time, "2026-12-14T10:00:03.000000");
        assert!(parse_list("not json").is_err());
        assert_eq!(parse_list("{}").unwrap(), RepoListing::default());
    }

    #[test]
    fn parses_create() {
        let json = r#"{
            "archive": {
                "command_line": ["borg", "create"], "duration": 12.5, "end": "2026-12-14T10:00:15.000000",
                "id": "cc33", "limits": {"max_archive_size": 0.0001}, "name": "ultima-pc-2026-12-14T10:00:00",
                "start": "2026-12-14T10:00:03.000000",
                "stats": {"compressed_size": 900, "deduplicated_size": 120, "nfiles": 42, "original_size": 1000}
            },
            "cache": {"path": "/x", "stats": {}},
            "encryption": {"mode": "repokey-blake2"},
            "repository": {"id": "r", "last_modified": "x", "location": "/x"}
        }"#;
        let s = parse_create(json).unwrap();
        assert_eq!(s.name, "ultima-pc-2026-12-14T10:00:00");
        assert_eq!(s.original_size, 1000);
        assert_eq!(s.deduplicated_size, 120);
        assert_eq!(s.nfiles, 42);
        assert!((s.duration_secs - 12.5).abs() < f64::EPSILON);
        assert!(parse_create("{}").is_err());
    }
}
