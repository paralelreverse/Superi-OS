//! What is inside the box of a Windows program: its folder of files ("prefix"), the entries its
//! installer put into the Start menu, and the entries ProtOS makes of them.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_security_core::windows_sandbox::sanitize_winapp_slug;

/// Something the person can open. `windows_path` is a shortcut or a program (`C:\...`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub windows_path: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub window_class: Option<String>,
}

/// A folder of a program that is still on the Windows partition. The box sees it, and can only read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromWindows {
    pub from: PathBuf,
    /// Where the program expects it, inside the box.
    pub to: PathBuf,
}

/// The list of these folders, in the folder of the box.
pub const FROM_WINDOWS: &str = "from-windows.json";

pub fn from_windows(app_root: &Path) -> Vec<FromWindows> {
    fs::read_to_string(app_root.join(FROM_WINDOWS)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn prefix_dir(app_root: &Path) -> PathBuf {
    app_root.join("prefix")
}

/// `C:` has to exist before Wine starts for the first time: it only makes the letters itself when
/// there is no folder for them yet, and then it adds `Z:` for the whole file system.
pub fn prepare_prefix(app_root: &Path) -> io::Result<()> {
    let prefix = prefix_dir(app_root);
    fs::create_dir_all(prefix.join("drive_c"))?;
    let letters = prefix.join("dosdevices");
    fs::create_dir_all(&letters)?;
    #[cfg(unix)]
    if letters.join("c:").symlink_metadata().is_err() {
        std::os::unix::fs::symlink("../drive_c", letters.join("c:"))?;
    }
    Ok(())
}

fn walk(dir: &Path, deep: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        match e.file_type() {
            Ok(t) if t.is_dir() && deep > 0 => walk(&e.path(), deep - 1, found),
            Ok(t) if t.is_file() => found.push(e.path()),
            _ => {}
        }
    }
}

fn files_of(dir: &Path, deep: usize, ending: &str) -> Vec<PathBuf> {
    let mut all = Vec::new();
    walk(dir, deep, &mut all);
    all.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ending)));
    all
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().trim().to_string()
}

/// `drive_c/A/b.lnk` as `C:\A\b.lnk`.
fn windows_path(drive_c: &Path, file: &Path) -> Option<String> {
    let inside = file.strip_prefix(drive_c).ok()?;
    let parts: Vec<_> = inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Some(format!("C:\\{}", parts.join("\\")))
}

/// Shortcuts and programs nobody opens to work with them.
pub fn is_side_thing(name: &str) -> bool {
    let n = name.to_lowercase();
    ["uninst", "unins0", "remove ", "readme", "read me", "license", "licence", "help", "website", "web site", "homepage", "home page",
     "manual", "documentation", "release notes", "what's new", "changelog", "faq", "on the web", "crash", "report", "update", "vcredist", "elevat"]
        .iter()
        .any(|w| n.contains(w))
}

/// The entries of the program's own menu and desktop. Each name counts once.
fn shortcuts(app_root: &Path) -> Vec<Program> {
    let drive_c = prefix_dir(app_root).join("drive_c");
    let mut links = files_of(&drive_c.join("ProgramData/Microsoft/Windows/Start Menu"), 6, "lnk");
    let mut homes: Vec<PathBuf> = fs::read_dir(drive_c.join("users")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    homes.sort();
    for home in &homes {
        links.extend(files_of(&home.join("AppData/Roaming/Microsoft/Windows/Start Menu"), 6, "lnk"));
    }
    for home in &homes {
        links.extend(files_of(&home.join("Desktop"), 0, "lnk"));
    }
    let mut found: Vec<Program> = Vec::new();
    for link in links {
        let name = stem(&link);
        let at_start = link.components().any(|c| c.as_os_str().eq_ignore_ascii_case("startup"));
        if at_start || is_side_thing(&name) || found.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
            continue;
        }
        if let Some(windows_path) = windows_path(&drive_c, &link) {
            let (icon, window_class) = menu_details(app_root, &name);
            found.push(Program { name, windows_path, icon, window_class });
        }
    }
    found
}

/// Wine writes a menu entry for every shortcut into the box, with the picture taken out of the program.
fn menu_details(app_root: &Path, name: &str) -> (Option<String>, Option<String>) {
    let entry = files_of(&app_root.join("applications"), 8, "desktop").into_iter().find(|p| stem(p).eq_ignore_ascii_case(name));
    let text = entry.and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
    let line = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    (line("Icon="), line("StartupWMClass="))
}

/// Folders every Windows has. Nothing in them is what was installed.
const OF_WINDOWS: [&str; 6] = ["common files", "internet explorer", "windows media player", "windows nt", "windowspowershell", "windows mail"];

/// For installers that make no shortcut: the largest program in every new folder.
fn installed_folders(app_root: &Path) -> Vec<Program> {
    let drive_c = prefix_dir(app_root).join("drive_c");
    let mut places = vec![drive_c.join("Program Files"), drive_c.join("Program Files (x86)")];
    for home in fs::read_dir(drive_c.join("users")).into_iter().flatten().flatten() {
        places.push(home.path().join("AppData/Local/Programs"));
    }
    let mut found = Vec::new();
    for folder in places.iter().filter_map(|p| fs::read_dir(p).ok()).flatten().flatten() {
        let name = folder.file_name().to_string_lossy().into_owned();
        if !folder.path().is_dir() || OF_WINDOWS.contains(&name.to_lowercase().as_str()) {
            continue;
        }
        let size = |p: &PathBuf| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let main = files_of(&folder.path(), 3, "exe").into_iter().filter(|p| !is_side_thing(&stem(p))).max_by_key(size);
        if let Some(windows_path) = main.as_deref().and_then(|p| windows_path(&drive_c, p)) {
            found.push(Program { name, windows_path, icon: None, window_class: None });
        }
    }
    found
}

/// Everything the installer has added, what the installer was called after first.
pub fn installed(app_root: &Path, slug: &str) -> Vec<Program> {
    let mut found = shortcuts(app_root);
    if found.is_empty() {
        found = installed_folders(app_root);
    }
    let letters = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let wanted = letters(slug);
    let alike = |name: &str| letters(name).chars().zip(wanted.chars()).take_while(|(a, b)| a == b).count();
    found.sort_by_key(|p| (std::cmp::Reverse(alike(&p.name).min(6)), p.name.len()));
    found
}

/// Does this file install something, or is it the program itself?
pub fn is_installer(file: &Path) -> bool {
    use std::io::Read;
    let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if name.ends_with(".msi") || ["setup", "install"].iter().any(|w| name.contains(w)) {
        return true;
    }
    let mut start = Vec::new();
    let Ok(open) = fs::File::open(file) else { return false };
    if open.take(4 << 20).read_to_end(&mut start).is_err() {
        return false;
    }
    let has = |word: &str| {
        let wide: Vec<u8> = word.bytes().flat_map(|b| [b, 0]).collect();
        start.windows(word.len()).any(|w| w == word.as_bytes()) || start.windows(wide.len()).any(|w| w == wide.as_slice())
    };
    ["Nullsoft", "Inno Setup", "InstallShield", "WixBundle", "Installer", "Setup"].into_iter().any(has)
}

/// Keep a program that needs no installing inside the box, so that the download can be deleted.
pub fn keep_portable(app_root: &Path, file: &Path, name: &str) -> io::Result<Program> {
    let file_name = file.file_name().unwrap_or_default();
    let target = prefix_dir(app_root).join("drive_c/Programs");
    fs::create_dir_all(&target)?;
    fs::copy(file, target.join(file_name))?;
    Ok(Program {
        name: name.to_string(),
        windows_path: format!("C:\\Programs\\{}", file_name.to_string_lossy()),
        icon: None,
        window_class: Some(file_name.to_string_lossy().to_lowercase()),
    })
}

fn list_path(app_root: &Path) -> PathBuf {
    app_root.join("programs.json")
}

pub fn load(app_root: &Path) -> Vec<Program> {
    fs::read_to_string(list_path(app_root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(app_root: &Path, programs: &[Program]) -> io::Result<()> {
    fs::write(list_path(app_root), serde_json::to_string_pretty(programs)?)
}

/// The first program has the plain name. Settings and the Store count only that one as the app.
pub fn entry_file_name(slug: &str, n: usize) -> String {
    let slug = sanitize_winapp_slug(slug);
    if n == 0 { format!("ultima-winapp-{slug}.desktop") } else { format!("ultima-winapp-{slug}--{n}.desktop") }
}

fn entry(slug: &str, n: usize, p: &Program) -> String {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    let slug = sanitize_winapp_slug(slug);
    let class = p.window_class.as_deref().map(|c| format!("StartupWMClass={}\n", clean(c))).unwrap_or_default();
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName={}\nComment=Windows program\nExec=ultima-winbox run {slug} --program {n}\nIcon={}\nTerminal=false\nCategories=Wine;\n{class}X-Ultima-AppId=bottle:{slug}\nX-Ultima-Runtime=Windows\n",
        clean(&p.name),
        clean(p.icon.as_deref().unwrap_or("application-x-ms-dos-executable")),
    )
}

/// Write the menu entries and pictures of all programs in this box; entries that are gone go away.
pub fn publish(app_root: &Path, data_home: &Path, slug: &str, programs: &[Program]) -> io::Result<()> {
    fs::write(list_path(app_root), serde_json::to_string_pretty(programs)?)?;
    copy_pictures(&app_root.join("icons"), &data_home.join("icons"), programs)?;
    let menu = data_home.join("applications");
    fs::create_dir_all(&menu)?;
    let names: Vec<String> = (0..programs.len()).map(|n| entry_file_name(slug, n)).collect();
    for old in entries_of(&menu, slug) {
        if !names.iter().any(|n| old.ends_with(n)) {
            let _ = fs::remove_file(old);
        }
    }
    for (n, p) in programs.iter().enumerate() {
        fs::write(menu.join(&names[n]), entry(slug, n, p))?;
    }
    Ok(())
}

/// All menu entries of one box.
pub fn entries_of(menu: &Path, slug: &str) -> Vec<PathBuf> {
    let first = entry_file_name(slug, 0);
    let more = format!("{}--", first.trim_end_matches(".desktop"));
    fs::read_dir(menu)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name == first || (name.starts_with(&more) && name.ends_with(".desktop"))
        })
        .map(|e| e.path())
        .collect()
}

fn copy_pictures(from: &Path, to: &Path, programs: &[Program]) -> io::Result<()> {
    let mut all = Vec::new();
    walk(from, 4, &mut all);
    for picture in all {
        let wanted = programs.iter().any(|p| p.icon.as_deref() == Some(picture.file_stem().unwrap_or_default().to_string_lossy().as_ref()));
        if let (true, Ok(inside)) = (wanted, picture.strip_prefix(from)) {
            let target = to.join(inside);
            if let Some(dir) = target.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::copy(&picture, target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, file: &str, bytes: &[u8]) {
        let p = root.join(file);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    #[test]
    fn finds_what_was_installed_and_writes_the_menu() {
        let root = std::env::temp_dir().join(format!("ultima_programs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (app, data) = (root.join("app"), root.join("data"));
        let menu = "prefix/drive_c/ProgramData/Microsoft/Windows/Start Menu/Programs";
        put(&app, &format!("{menu}/7-Zip/7-Zip Help.lnk"), b"");
        put(&app, &format!("{menu}/7-Zip/7-Zip File Manager.lnk"), b"");
        put(&app, "prefix/drive_c/users/Public/Desktop/Tool.lnk", b"");
        put(&app, "applications/wine/Programs/7-Zip/7-Zip File Manager.desktop", b"[Desktop Entry]\nIcon=12AB_7zFM.0\nStartupWMClass=7zfm.exe\n");
        put(&app, "icons/hicolor/48x48/apps/12AB_7zFM.0.png", b"png");
        let all = installed(&app, "7zip");
        assert_eq!(all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["7-Zip File Manager", "Tool"]);
        assert_eq!(all[0].windows_path, r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\7-Zip\7-Zip File Manager.lnk");

        put(&data, "applications/ultima-winapp-7zip--5.desktop", b"old");
        put(&data, "applications/ultima-winapp-7zip-extra.desktop", b"another app");
        publish(&app, &data, "7zip", &all).unwrap();
        assert_eq!(load(&app), all);
        assert_eq!(entries_of(&data.join("applications"), "7zip").len(), 2);
        assert!(data.join("applications/ultima-winapp-7zip-extra.desktop").exists());
        assert!(data.join("icons/hicolor/48x48/apps/12AB_7zFM.0.png").exists());
        let text = fs::read_to_string(data.join("applications/ultima-winapp-7zip.desktop")).unwrap();
        assert!(text.contains("Exec=ultima-winbox run 7zip --program 0\nIcon=12AB_7zFM.0"), "{text}");
        assert!(text.contains("X-Ultima-AppId=bottle:7zip"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn without_shortcuts_the_largest_program_counts() {
        let app = std::env::temp_dir().join(format!("ultima_folders_{}", std::process::id()));
        let _ = fs::remove_dir_all(&app);
        put(&app, "prefix/drive_c/Program Files/Internet Explorer/iexplore.exe", &[0; 900]);
        assert!(installed(&app, "cad").is_empty());
        put(&app, "prefix/drive_c/Program Files/Cad/uninstall.exe", &[0; 500]);
        put(&app, "prefix/drive_c/Program Files/Cad/bin/cad.exe", &[0; 100]);
        let all = installed(&app, "cad");
        assert_eq!((all.len(), all[0].windows_path.as_str()), (1, r"C:\Program Files\Cad\bin\cad.exe"));

        put(&app, "putty.exe", b"MZ just a program");
        put(&app, "npp.exe", b"MZ ... Nullsoft Install System");
        assert!(!is_installer(&app.join("putty.exe")) && is_installer(&app.join("npp.exe")) && is_installer(Path::new("/x/A.MSI")));
        let kept = keep_portable(&app, &app.join("putty.exe"), "PuTTY").unwrap();
        assert_eq!(kept.windows_path, r"C:\Programs\putty.exe");
        assert!(prefix_dir(&app).join("drive_c/Programs/putty.exe").exists());
        let _ = fs::remove_dir_all(&app);
    }
}
