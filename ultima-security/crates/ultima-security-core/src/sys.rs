//! Process identity helpers.

use std::fs;

/// Real UID of the current process, read from `/proc/self/status`.
///
/// Do not use the `UID` environment variable for this: it is a bash shell variable that
/// is not exported, so systemd user services never see it.
pub fn current_uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    parse_real_uid(&status)
}

/// Parse the real UID (first field of the `Uid:` line) from `/proc/<pid>/status` text.
pub fn parse_real_uid(status_text: &str) -> Option<u32> {
    status_text
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|uid| uid.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_uid_from_proc_status() {
        let status = "Name:\tultima-freezer\nUmask:\t0022\nUid:\t1001\t1001\t1001\t1001\nGid:\t1001\t1001\t1001\t1001\n";
        assert_eq!(parse_real_uid(status), Some(1001));
        assert_eq!(parse_real_uid("Name:\tx\n"), None);
    }
}
