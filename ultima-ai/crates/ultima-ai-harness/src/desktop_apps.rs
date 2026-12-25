//! FreeDesktop `.desktop` entry scanner and non-shell application launcher for Ultima Assistant.
//!
//! Covers native RPM/system apps, user apps, Flatpaks, and sandboxed Windows apps
//! (`X-Ultima-AppId=bottle:...` / `umu:...`). Launches via `gio launch <file.desktop>`
//! (falling back to `gtk-launch` or direct quote-aware `Exec=` argv tokenization),
//! NEVER via `sh -c`.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledDesktopApp {
    /// Desktop entry ID without `.desktop` suffix (e.g. `org.ultima.Files`).
    pub desktop_id: String,
    /// Full path to the `.desktop` file on disk.
    pub desktop_path: PathBuf,
    pub name: String,
    pub generic_name: Option<String>,
    pub keywords: Vec<String>,
    pub exec_raw: String,
    pub dbus_activatable: bool,
    pub ultima_app_id: Option<String>,
    pub runtime: Option<String>,
}

/// Parse a single `.desktop` file into an `InstalledDesktopApp`.
/// Skips `NoDisplay=true`, `Hidden=true`, `X-CosmicApplet=true`, and non-`Application` entries.
pub fn parse_desktop_entry(desktop_path: &Path, content: &str) -> Option<InstalledDesktopApp> {
    let desktop_id = desktop_path
        .file_stem()
        .and_then(|s| s.to_str())?
        .to_string();

    let mut in_entry = false;
    let mut entry_type = String::new();
    let mut name: Option<String> = None;
    let mut generic_name: Option<String> = None;
    let mut keywords = Vec::new();
    let mut exec_raw: Option<String> = None;
    let mut no_display = false;
    let mut hidden = false;
    let mut is_applet = false;
    let mut dbus_activatable = false;
    let mut ultima_app_id: Option<String> = None;
    let mut runtime: Option<String> = None;

    for raw in content.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Type" => entry_type = val.to_string(),
            "Name" if name.is_none() => name = Some(val.to_string()),
            "GenericName" if generic_name.is_none() => generic_name = Some(val.to_string()),
            "Keywords" => {
                keywords = val
                    .split(';')
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "Exec" => exec_raw = Some(val.to_string()),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "DBusActivatable" => dbus_activatable = val.eq_ignore_ascii_case("true"),
            "X-CosmicApplet" => is_applet = val.eq_ignore_ascii_case("true"),
            "X-Ultima-AppId" if !val.is_empty() => ultima_app_id = Some(val.to_string()),
            "X-Ultima-Runtime" if !val.is_empty() => runtime = Some(val.to_string()),
            _ => {}
        }
    }

    if entry_type != "Application" || no_display || hidden || is_applet {
        return None;
    }

    let exec_raw = exec_raw.filter(|s| !s.is_empty())?;
    let name = name.filter(|s| !s.is_empty())?;

    Some(InstalledDesktopApp {
        desktop_id,
        desktop_path: desktop_path.to_path_buf(),
        name,
        generic_name,
        keywords,
        exec_raw,
        dbus_activatable,
        ultima_app_id,
        runtime,
    })
}

/// Scan `.desktop` entries across `dirs` in priority order (earlier directories win on duplicate ID).
pub fn scan_desktop_dirs(dirs: &[PathBuf]) -> Vec<InstalledDesktopApp> {
    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();
    for dir in dirs {
        let Ok(read_dir) = fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = read_dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("desktop"))
            .collect();
        paths.sort();
        for path in paths {
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            if let Some(entry) = parse_desktop_entry(&path, &raw) {
                if seen_ids.insert(entry.desktop_id.to_lowercase()) {
                    apps.push(entry);
                }
            }
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

/// Standard XDG, user, Flatpak, and system `.desktop` directories in override priority order.
pub fn standard_application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let local_data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::data_local_dir);
    if let Some(local) = local_data {
        dirs.push(local.join("applications"));
        dirs.push(local.join("flatpak/exports/share/applications"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs.push(PathBuf::from("/usr/local/share/applications"));
    dirs.push(PathBuf::from("/usr/share/applications"));
    dirs
}

/// Scan all installed desktop applications on the system (native, Flatpak, Windows bottles).
pub fn scan_installed_apps() -> Vec<InstalledDesktopApp> {
    scan_desktop_dirs(&standard_application_dirs())
}

/// Match a user/model app name, desktop ID, or `X-Ultima-AppId` against scanned desktop entries.
pub fn find_desktop_app<'a>(
    query: &str,
    apps: &'a [InstalledDesktopApp],
) -> Option<&'a InstalledDesktopApp> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let q_low = q.to_lowercase();
    let q_no_ext = q_low.strip_suffix(".desktop").unwrap_or(&q_low);

    // 1. Exact desktop_id or X-Ultima-AppId match
    if let Some(hit) = apps.iter().find(|a| {
        a.desktop_id.eq_ignore_ascii_case(q_no_ext)
            || a.ultima_app_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(q_no_ext))
    }) {
        return Some(hit);
    }

    // 2. Exact Name match
    if let Some(hit) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(q_no_ext)) {
        return Some(hit);
    }

    // 3. Last dot-segment of desktop_id (e.g. "FreeCAD" -> org.freecad.FreeCAD, "Files" -> org.ultima.Files)
    if let Some(hit) = apps.iter().find(|a| {
        a.desktop_id
            .rsplit('.')
            .next()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(q_no_ext))
    }) {
        return Some(hit);
    }

    // 4. Word/prefix match on Name (preferring Ultima-branded apps on ties)
    let mut candidates: Vec<(u8, &InstalledDesktopApp)> = apps
        .iter()
        .filter_map(|a| {
            let name_low = a.name.to_lowercase();
            let id_low = a.desktop_id.to_lowercase();
            let ultima_bonus: u8 = if id_low.starts_with("org.ultima.") {
                0
            } else {
                1
            };
            if name_low.starts_with(q_no_ext)
                || name_low.split_whitespace().any(|w| w == q_no_ext)
            {
                Some((ultima_bonus, a))
            } else if name_low.contains(q_no_ext)
                || id_low.contains(q_no_ext)
                || a.generic_name
                    .as_deref()
                    .is_some_and(|g| g.to_lowercase().contains(q_no_ext))
                || a.keywords.iter().any(|kw| kw == q_no_ext || kw.contains(q_no_ext))
            {
                Some((2 + ultima_bonus, a))
            } else {
                None
            }
        })
        .collect();

    candidates.sort_by_key(|(rank, a)| (*rank, a.name.len()));
    candidates.into_iter().next().map(|(_, a)| a)
}

/// Tokenize a FreeDesktop `Exec=` line without invoking any shell, stripping field codes
/// (or substituting `target` for `%u`/`%U`/`%f`/`%F`).
pub fn tokenize_desktop_exec(exec_raw: &str, target: Option<&str>) -> Vec<String> {
    let mut raw_tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in exec_raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    raw_tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        raw_tokens.push(current);
    }

    let mut out = Vec::with_capacity(raw_tokens.len() + 1);
    let mut substituted = false;
    for tok in raw_tokens {
        match tok.as_str() {
            "%u" | "%U" | "%f" | "%F" => {
                if let Some(t) = target {
                    if !substituted {
                        out.push(t.to_string());
                        substituted = true;
                    }
                }
            }
            "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            _ => out.push(tok),
        }
    }
    if let Some(t) = target {
        if !substituted && !out.is_empty() {
            out.push(t.to_string());
        }
    }
    out
}

/// How an app is started that waits for a call on D-Bus. `gio launch` sends that call and ends at once,
/// now and then before the call has left, and then nothing opens. `gapplication` waits for the answer.
fn activation_plan(app: &InstalledDesktopApp, target: Option<&str>) -> Option<(String, Vec<String>)> {
    let target = target.filter(|t| !t.trim().is_empty()).map(String::from);
    app.dbus_activatable.then(|| {
        let args = ["launch".into(), app.desktop_id.clone()].into_iter().chain(target).collect();
        ("gapplication".into(), args)
    })
}

/// Build a non-shell command `(program, args)` to launch `app`, preferring `gio launch`.
pub fn build_desktop_launch_plan(
    app: &InstalledDesktopApp,
    target: Option<&str>,
    has_gio: bool,
    has_gtk_launch: bool,
) -> Result<(String, Vec<String>), String> {
    if has_gio {
        let mut args = vec![
            "launch".to_string(),
            app.desktop_path.to_string_lossy().into_owned(),
        ];
        if let Some(t) = target.filter(|s| !s.trim().is_empty()) {
            args.push(t.to_string());
        }
        return Ok(("gio".into(), args));
    }
    if has_gtk_launch {
        let mut args = vec![app.desktop_id.clone()];
        if let Some(t) = target.filter(|s| !s.trim().is_empty()) {
            args.push(t.to_string());
        }
        return Ok(("gtk-launch".into(), args));
    }
    let argv = tokenize_desktop_exec(&app.exec_raw, target.filter(|s| !s.trim().is_empty()));
    let Some((prog, rest)) = argv.split_first() else {
        return Err(format!(
            "Desktop entry `{}` has an empty Exec line",
            app.desktop_id
        ));
    };
    Ok((prog.clone(), rest.to_vec()))
}

pub fn command_in_path(program: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(program).is_file())
}

/// The words that start `program` as a service of its own of the user's systemd.
///
/// The assistant may be cut off from the internet, and that holds for everything in its scope. What it
/// opens for the person must not inherit that, nor end together with the assistant.
fn outside_plan(program: &str, args: &[String], set: impl Fn(&str) -> bool) -> Vec<String> {
    let mut words: Vec<String> = ["--user", "--quiet", "--collect", "--property=ExitType=cgroup"]
        .map(String::from)
        .into();
    for name in ["WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "XDG_DATA_DIRS", "LANG", "PATH"] {
        if set(name) {
            words.push(format!("--setenv={name}"));
        }
    }
    words.push("--".into());
    words.push(program.into());
    words.extend_from_slice(args);
    words
}

/// Start a program and come back at once, not only when the person closes it.
pub fn start_outside(program: &str, args: &[String]) -> Result<(), String> {
    use std::process::Stdio;
    if command_in_path("systemd-run") {
        // Nothing of the started program holds these pipes, so this ends right after the start.
        let started = Command::new("systemd-run")
            .args(outside_plan(program, args, |name| std::env::var_os(name).is_some()))
            .stdin(Stdio::null())
            .output();
        match started {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => tracing::warn!("systemd-run {program}: {}", String::from_utf8_lossy(&out.stderr).trim()),
            Err(e) => tracing::warn!("systemd-run {program}: {e}"),
        }
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start `{program}`: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Launch `app` without a shell. `Err` if it cannot be started.
pub fn launch_desktop_app(
    app: &InstalledDesktopApp,
    target: Option<&str>,
) -> Result<String, String> {
    let has_gio = command_in_path("gio");
    let has_gtk_launch = !has_gio && command_in_path("gtk-launch");
    let (program, args) = match activation_plan(app, target) {
        Some(plan) if command_in_path("gapplication") => plan,
        _ => build_desktop_launch_plan(app, target, has_gio, has_gtk_launch)?,
    };

    start_outside(&program, &args).map_err(|e| format!("{}: {e}", app.name))?;
    Ok(format!("Launched {}", app.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opened_apps_run_outside_of_the_assistant() {
        let words = outside_plan("gio", &["launch".into(), "/a b.desktop".into()], |name| name == "WAYLAND_DISPLAY");
        assert_eq!(words.join("|"), "--user|--quiet|--collect|--property=ExitType=cgroup|--setenv=WAYLAND_DISPLAY|--|gio|launch|/a b.desktop");
    }

    #[test]
    fn apps_on_dbus_get_a_call_that_is_waited_for() {
        let entry = |more: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName=Disks\nExec=gnome-disks\n{more}");
            parse_desktop_entry(Path::new("/a/org.gnome.DiskUtility.desktop"), &text).unwrap()
        };
        let (program, args) = activation_plan(&entry("DBusActivatable=true\n"), Some("/b.img")).unwrap();
        assert_eq!((program.as_str(), args.join("|").as_str()), ("gapplication", "launch|org.gnome.DiskUtility|/b.img"));
        assert!(activation_plan(&entry("DBusActivatable=false\n"), None).is_none());
        assert!(activation_plan(&entry(""), None).is_none());
    }

    #[test]
    fn starting_an_app_does_not_wait_for_its_end() {
        let began = std::time::Instant::now();
        start_outside("sleep", &["20".into()]).unwrap();
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn scans_native_flatpak_and_windows_apps_and_skips_applets() {
        let root = std::env::temp_dir().join(format!(
            "ultima_desktop_apps_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let user_dir = root.join("user_apps");
        let flatpak_dir = root.join("flatpak_apps");
        let sys_dir = root.join("sys_apps");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(&flatpak_dir).unwrap();
        fs::create_dir_all(&sys_dir).unwrap();

        fs::write(
            sys_dir.join("org.ultima.Files.desktop"),
            "[Desktop Entry]\nType=Application\nName=Files\nExec=cosmic-files %U\n",
        )
        .unwrap();
        fs::write(
            flatpak_dir.join("org.freecad.FreeCAD.desktop"),
            "[Desktop Entry]\nType=Application\nName=FreeCAD\nGenericName=3D CAD Modeler\nExec=/usr/bin/flatpak run --branch=stable org.freecad.FreeCAD %F\n",
        )
        .unwrap();
        fs::write(
            user_dir.join("ultima-winapp-notepadpp.desktop"),
            "[Desktop Entry]\nType=Application\nName=Notepad++\nExec=ultima-winbox run notepadpp %F\nX-Ultima-AppId=bottle:notepadpp\nX-Ultima-Runtime=Windows\n",
        )
        .unwrap();
        fs::write(
            sys_dir.join("org.ultima.Shell.StartMenu.desktop"),
            "[Desktop Entry]\nType=Application\nName=ProtOS Start\nExec=ultima-applet-start\nNoDisplay=true\nX-CosmicApplet=true\n",
        )
        .unwrap();

        let apps = scan_desktop_dirs(&[user_dir, flatpak_dir, sys_dir]);
        assert_eq!(apps.len(), 3);

        let freecad = find_desktop_app("FreeCAD", &apps).expect("flatpak FreeCAD");
        assert_eq!(freecad.desktop_id, "org.freecad.FreeCAD");

        let npp = find_desktop_app("bottle:notepadpp", &apps).expect("windows app by X-Ultima-AppId");
        assert_eq!(npp.name, "Notepad++");
        assert_eq!(npp.runtime.as_deref(), Some("Windows"));

        let files = find_desktop_app("Files", &apps).expect("Files");
        assert_eq!(files.desktop_id, "org.ultima.Files");

        // gio launch plan never uses a shell
        let (prog, args) = build_desktop_launch_plan(freecad, Some("/home/u/part.fcstd"), true, true).unwrap();
        assert_eq!(prog, "gio");
        assert_eq!(args[0], "launch");
        assert!(args[1].ends_with("org.freecad.FreeCAD.desktop"));
        assert_eq!(args[2], "/home/u/part.fcstd");

        // Fallback Exec= tokenization strips %F and substitutes target with zero sh -c
        let (prog2, args2) = build_desktop_launch_plan(freecad, Some("/home/u/part.fcstd"), false, false).unwrap();
        assert_eq!(prog2, "/usr/bin/flatpak");
        assert_eq!(
            args2,
            vec!["run", "--branch=stable", "org.freecad.FreeCAD", "/home/u/part.fcstd"]
        );

        let _ = fs::remove_dir_all(&root);
    }
}
