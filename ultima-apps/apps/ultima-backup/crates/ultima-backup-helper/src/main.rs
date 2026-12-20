//! `ultima-backup-helper`: installed at `/usr/libexec/ultima/ultima-backup-helper` and
//! only ever started through `pkexec`, which checks the polkit action for the verb
//! (`org.ultima.backup.*`) before this runs as root.
//!
//! It accepts exactly one fixed verb and runs exactly one fixed command for it (see
//! `ultima_backup_core::privileged::root_command`), with a clean environment. It takes
//! no paths, no options and no input from the caller, so it cannot be used to run
//! anything else. The argument checks live in the core crate and are unit-tested there;
//! this binary has no tests of its own because running it would run the real command.

use std::process::{Command, ExitCode};
use ultima_backup_core::privileged::{parse_helper_args, root_command};

/// sysexits.h
const EX_USAGE: u8 = 64;
const EX_NOPERM: u8 = 77;
const EX_UNAVAILABLE: u8 = 69;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verb = match parse_helper_args(&args) {
        Ok(verb) => verb,
        Err(err) => {
            eprintln!("ultima-backup-helper: {err}");
            eprintln!("usage: pkexec ultima-backup-helper rollback|factory-reset|cancel-factory-reset");
            return ExitCode::from(EX_USAGE);
        }
    };

    // pkexec sets PKEXEC_UID. Refuse to be run any other way (e.g. by a setuid wrapper
    // or a plain sudo), so every run went through polkit.
    let Some(caller) = std::env::var_os("PKEXEC_UID") else {
        eprintln!("ultima-backup-helper: must be started through pkexec");
        return ExitCode::from(EX_NOPERM);
    };

    let spec = root_command(verb);
    eprintln!(
        "ultima-backup-helper: uid {} requested {}: running {}",
        caller.to_string_lossy(),
        verb.as_arg(),
        spec.display()
    );

    let status = Command::new(&spec.program)
        .args(&spec.args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin")
        .env("LANG", "C.UTF-8")
        .status();

    match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => {
            let code = s.code().unwrap_or(1).clamp(1, 255) as u8;
            // Keep pkexec's own codes (126/127) unambiguous for the app.
            ExitCode::from(if code == 126 || code == 127 { 1 } else { code })
        }
        Err(err) => {
            eprintln!("ultima-backup-helper: could not run {}: {err}", spec.program);
            ExitCode::from(EX_UNAVAILABLE)
        }
    }
}
