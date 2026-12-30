//! Input validation for identifiers and paths that arrive over the session D-Bus.
//!
//! Every value checked here ends up in a file path, a Flatpak override INI file, or an
//! `nft -f` script that may run as root, so anything outside a small, known-safe
//! character set is rejected rather than escaped.

/// Maximum length Flatpak accepts for an application ID.
pub const MAX_APP_ID_LEN: usize = 255;

fn is_id_element(element: &str) -> bool {
    let mut chars = element.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Reverse-DNS Flatpak application ID such as `org.mozilla.firefox`.
///
/// Rejects empty elements, path separators, `..`, quotes, whitespace and control
/// characters, so the result is always safe to use as a single file name.
pub fn is_valid_flatpak_app_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_APP_ID_LEN {
        return false;
    }
    let elements: Vec<&str> = id.split('.').collect();
    elements.len() >= 2 && elements.iter().all(|e| is_id_element(e))
}

/// App IDs used in Ultima policies: a Flatpak ID, `bottle:<slug>`, `umu:<slug>` or `android:<package>`.
pub fn is_valid_policy_app_id(id: &str) -> bool {
    if let Some(package) = id.strip_prefix("android:") {
        return is_valid_android_package(package);
    }
    if let Some(slug) = id
        .strip_prefix("bottle:")
        .or_else(|| id.strip_prefix("umu:"))
    {
        return !slug.is_empty()
            && slug.len() <= MAX_APP_ID_LEN
            && slug != "."
            && slug != ".."
            && slug
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    }
    is_valid_flatpak_app_id(id)
}

/// The name of an Android app, e.g. `org.videolan.vlc`. Android's own rule, so it is always safe
/// as a single file name and in the name of a systemd unit.
pub fn is_valid_android_package(name: &str) -> bool {
    name.len() <= 200
        && name.contains('.')
        && name.split('.').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic()) && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// Relative cgroup v2 path under `/sys/fs/cgroup`, e.g.
/// `user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.example.App-12.scope`.
///
/// Only characters systemd uses in unescaped unit names are allowed (no quotes, spaces,
/// backslashes, `;`, `#` or braces), so the path can be embedded in an `nft` string literal.
pub fn is_safe_cgroup_rel_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 4096 || path.starts_with('/') {
        return false;
    }
    path.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | ':' | '+'))
    })
}

/// A single Flatpak `filesystems=` entry chosen by the user (Storage Scope "custom folder"),
/// e.g. `~/Games`, `/mnt/data:ro` or `xdg-documents/Projects:rw`.
///
/// Rejects `;` (which would split the entry), newlines (which would inject new INI keys or
/// sections), `..` components and anything that is not a home, absolute or `xdg-` path.
pub fn is_safe_flatpak_fs_entry(entry: &str) -> bool {
    if entry.is_empty() || entry.len() > 4096 {
        return false;
    }
    if entry
        .chars()
        .any(|c| c == ';' || c == '"' || c == '\\' || c.is_control())
    {
        return false;
    }
    let path = match entry.rsplit_once(':') {
        Some((p, mode)) if matches!(mode, "ro" | "rw" | "create") => p,
        Some(_) => return false,
        None => entry,
    };
    if path.contains(':') {
        return false;
    }
    let well_formed = path.starts_with("~/") || path.starts_with('/') || path.starts_with("xdg-");
    well_formed && !path.split('/').any(|segment| segment == "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_real_flatpak_ids_and_rejects_paths_and_injection() {
        assert!(is_valid_flatpak_app_id("org.mozilla.firefox"));
        assert!(is_valid_flatpak_app_id("com.valvesoftware.Steam"));
        assert!(is_valid_flatpak_app_id("io.github.some-app.Name_2"));

        assert!(!is_valid_flatpak_app_id(""));
        assert!(!is_valid_flatpak_app_id("firefox"));
        assert!(!is_valid_flatpak_app_id("../../.bashrc"));
        assert!(!is_valid_flatpak_app_id("/home/user/.config/autostart/x.desktop"));
        assert!(!is_valid_flatpak_app_id("org..example"));
        assert!(!is_valid_flatpak_app_id("org.example.App\n[Environment]"));
        assert!(!is_valid_flatpak_app_id("org.example.\"App"));
        assert!(!is_valid_flatpak_app_id("org.1example.App"));
    }

    #[test]
    fn accepts_bottle_and_umu_policy_ids() {
        assert!(is_valid_policy_app_id("bottle:cad-tool"));
        assert!(is_valid_policy_app_id("umu:cyberpunk"));
        assert!(is_valid_policy_app_id("org.example.App"));
        assert!(!is_valid_policy_app_id("bottle:"));
        assert!(!is_valid_policy_app_id("bottle:.."));
        assert!(!is_valid_policy_app_id("bottle:a/b"));
        assert!(!is_valid_policy_app_id("bottle:x\" drop"));
    }

    #[test]
    fn cgroup_paths_cannot_break_out_of_nft_string() {
        assert!(is_safe_cgroup_rel_path(
            "user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.mozilla.firefox-4821.scope"
        ));
        assert!(!is_safe_cgroup_rel_path(""));
        assert!(!is_safe_cgroup_rel_path("/user.slice"));
        assert!(!is_safe_cgroup_rel_path("user.slice/../system.slice"));
        assert!(!is_safe_cgroup_rel_path("app.slice/x.scope\" accept\n}"));
        assert!(!is_safe_cgroup_rel_path("app.slice/x\\x2d.scope"));
        assert!(!is_safe_cgroup_rel_path("app.slice/x y.scope"));
    }

    #[test]
    fn custom_folder_entries_cannot_inject_override_keys() {
        assert!(is_safe_flatpak_fs_entry("~/Games"));
        assert!(is_safe_flatpak_fs_entry("~/Projects:ro"));
        assert!(is_safe_flatpak_fs_entry("/mnt/data:rw"));
        assert!(is_safe_flatpak_fs_entry("xdg-documents/Work"));

        assert!(!is_safe_flatpak_fs_entry(""));
        assert!(!is_safe_flatpak_fs_entry("~/Games;home"));
        assert!(!is_safe_flatpak_fs_entry("~/Games\n[Environment]\nLD_PRELOAD=/tmp/x.so"));
        assert!(!is_safe_flatpak_fs_entry("~/../../etc"));
        assert!(!is_safe_flatpak_fs_entry("home"));
        assert!(!is_safe_flatpak_fs_entry("~/x:bogus"));
    }
}
