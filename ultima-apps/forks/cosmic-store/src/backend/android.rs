// SPDX-License-Identifier: GPL-3.0-only
//! Ultima Store backend for free Android apps from F-Droid (`android:<package>`).
//!
//! `ultima-androidbox` does the work: it gets the list and checks its signature, downloads and installs an
//! app. What is installed is in the start menu like any other app, and `org.ultima.Secpak` removes it.


use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use ultima_store_catalog::android::{self as list, App, Catalog, Installed, Said};

use super::{Backend, Package};
use crate::app_info::{AppIcon, AppInfo, AppProvide, AppRelease, AppScreenshot, AppUrl};
use crate::{AppId, AppstreamCache, Operation, OperationKind};

pub const SOURCE_ID: &str = "f-droid";
pub const SOURCE_NAME: &str = "F-Droid";
/// What is known about an app beside its texts, kept as `AppProvide::Id`
pub const MARK: &str = "ultima-android:";
/// The place of an app that is installed and not in the list
pub const ONLY_HERE: i64 = -1;
/// Someone who opens the Store after this time gets a new list for the next time.
const OLD: Duration = Duration::from_secs(3 * 86400);

fn data_home() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn app_id(package: &str) -> AppId {
    AppId::new(&format!("android:{package}"))
}

fn desktop_id(package: &str) -> String {
    format!("ultima-android-{package}")
}

/// The picture that was made when the app was installed
fn own_icon(package: &str) -> AppIcon {
    let file = data_home().join(format!("icons/hicolor/256x256/apps/{}.png", desktop_id(package)));
    AppIcon::Local(file.to_string_lossy().into_owned(), Some(256), Some(256), None)
}

fn mark(what: &str) -> AppProvide {
    AppProvide::Id(format!("{MARK}{what}"))
}

fn icons(app: &App, cache: &Path) -> Vec<AppIcon> {
    let mut all = vec![own_icon(&app.package)];
    if let Some((_, file)) = app.icon.rsplit_once('/') {
        // The name on F-Droid changes with the picture.
        let here = cache.join(format!("{}-{file}", app.package));
        all.push(AppIcon::Remote(format!("{}{}", list::SOURCE, app.icon), None, None, None));
        all.push(AppIcon::Local(here.to_string_lossy().into_owned(), Some(128), Some(128), None));
    } else {
        all.push(AppIcon::Stock("phone-symbolic".into()));
    }
    all
}

fn info(app: App, place: i64, cache: &Path) -> AppInfo {
    let mut provides = Vec::new();
    for (is, what) in [(list::is_tested(place), "tested"), (app.internet, "internet"), (app.files, "files")] {
        if is {
            provides.push(mark(what));
        }
    }
    provides.extend((0..list::GROUPS.len()).filter(|n| list::in_group(*n, &app.kinds)).map(|n| mark(&format!("group-{n}"))));
    provides.extend(app.warns.iter().map(|w| mark(&format!("warns-{w}"))));
    let mut urls = Vec::new();
    let links: [(&String, fn(String) -> AppUrl); 3] = [(&app.site, AppUrl::Homepage), (&app.issues, AppUrl::BugTracker), (&app.donate, AppUrl::Donation)];
    for (url, kind) in links {
        if !url.is_empty() {
            urls.push(kind(url.clone()));
        }
    }
    AppInfo {
        source_id: SOURCE_ID.to_string(),
        source_name: SOURCE_NAME.to_string(),
        icons: icons(&app, cache),
        name: app.name,
        summary: app.summary,
        developer_name: app.maker,
        description: app.about,
        license_opt: (!app.license.is_empty()).then_some(app.license),
        categories: vec!["X-Android".to_string()],
        desktop_ids: vec![desktop_id(&app.package)],
        provides,
        releases: vec![AppRelease {
            timestamp: Some(app.updated),
            version: app.version,
            description: (!app.news.is_empty()).then_some(app.news),
            url: None,
        }],
        screenshots: app
            .pictures
            .iter()
            .map(|p| AppScreenshot { caption: String::new(), url: format!("{}{p}", list::SOURCE) })
            .collect(),
        urls,
        priority: place,
        ..Default::default()
    }
}

/// An app that came from a file, not from the list
fn foreign(i: &Installed) -> AppInfo {
    AppInfo {
        source_id: SOURCE_ID.to_string(),
        source_name: "A file".to_string(),
        name: i.name.clone(),
        summary: "Android app".to_string(),
        description: "It was installed from a file and is not in the list. There are no updates for it here.".to_string(),
        desktop_ids: vec![desktop_id(&i.package)],
        icons: vec![own_icon(&i.package)],
        releases: vec![AppRelease { timestamp: None, version: i.version.clone(), description: None, url: None }],
        priority: ONLY_HERE,
        ..Default::default()
    }
}

/// Lets `ultima-androidbox` look for a newer list.
fn get_list() {
    match Command::new("ultima-androidbox").arg("refresh").stdin(Stdio::null()).output() {
        Ok(out) if out.status.success() => log::info!("Android apps: {}", String::from_utf8_lossy(&out.stdout).trim()),
        Ok(out) => log::warn!("the list of Android apps: {}", String::from_utf8_lossy(&out.stdout).trim()),
        Err(err) => log::warn!("ultima-androidbox: {err}"),
    }
}

#[derive(Debug)]
pub struct Android {
    caches: Vec<AppstreamCache>,
    /// Package, version code and maker of each one in the list, to see what is newer
    newest: HashMap<String, App>,
}

impl Android {
    pub fn new(locale: &str) -> Self {
        Self {
            caches: vec![AppstreamCache {
                source_id: SOURCE_ID.to_string(),
                source_name: SOURCE_NAME.to_string(),
                locale: locale.to_string(),
                ..AppstreamCache::default()
            }],
            newest: HashMap::new(),
        }
    }

    fn package(&self, i: &Installed, info: Arc<AppInfo>, version: String) -> Package {
        Package {
            id: app_id(&i.package),
            icon: self.caches[0].icon(&info),
            info,
            version,
            extra: HashMap::new(),
        }
    }
}

impl Backend for Android {
    fn load_caches(&mut self, refresh: bool) -> Result<(), Box<dyn Error>> {
        let home = data_home();
        let age = fs::metadata(ultima_store_catalog::android::catalog_file(&home))
            .and_then(|m| m.modified())
            .ok()
            .map(|t| t.elapsed().unwrap_or_default());
        match age {
            Some(age) if !refresh => {
                if age > OLD {
                    std::thread::spawn(get_list);
                }
            }
            _ => get_list(),
        }
        let cache = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("ultima-store/android-icons");
        let here = list::installed(&home);
        let have: HashSet<&str> = here.iter().map(|i| i.package.as_str()).collect();
        self.newest.clear();
        let infos = &mut self.caches[0].infos;
        infos.clear();
        for (app, place) in list::shown(Catalog::load(&home).unwrap_or_default(), Path::new(list::TESTED)) {
            if have.contains(app.package.as_str()) {
                self.newest.insert(app.package.clone(), app.clone());
            }
            infos.insert(app_id(&app.package), Arc::new(info(app, place, &cache)));
        }
        for i in &here {
            infos.entry(app_id(&i.package)).or_insert_with(|| Arc::new(foreign(i)));
        }
        Ok(())
    }

    fn info_caches(&self) -> &[AppstreamCache] {
        &self.caches
    }

    fn installed(&self) -> Result<Vec<Package>, Box<dyn Error>> {
        Ok(list::installed(&data_home())
            .iter()
            .map(|i| {
                let info = self.caches[0].infos.get(&app_id(&i.package)).cloned().unwrap_or_else(|| Arc::new(foreign(i)));
                self.package(i, info, i.version.clone())
            })
            .collect())
    }

    fn updates(&self) -> Result<Vec<Package>, Box<dyn Error>> {
        Ok(list::installed(&data_home())
            .iter()
            .filter_map(|i| {
                let newest = self.newest.get(&i.package).filter(|app| i.can_become(app))?;
                let info = self.caches[0].infos.get(&app_id(&i.package))?.clone();
                Some(self.package(i, info, newest.version.clone()))
            })
            .collect())
    }

    fn file_packages(&self, _path: &str) -> Result<Vec<Package>, Box<dyn Error>> {
        Ok(Vec::new())
    }

    fn operation(&self, op: &Operation, mut f: Box<dyn FnMut(f32) + 'static>) -> Result<(), Box<dyn Error>> {
        let package = op
            .package_ids
            .first()
            .and_then(|id| id.raw().strip_prefix("android:"))
            .ok_or("This is no Android app.")?;
        match op.kind {
            OperationKind::Install | OperationKind::Update => {
                f(1.0);
                let mut child = Command::new("ultima-androidbox")
                    .args(["get", package])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(|e| format!("Android apps cannot be installed now: {e}"))?;
                let mut result = Err("The app could not be installed.".to_string());
                for line in BufReader::new(child.stdout.take().ok_or("no answer")?).lines().map_while(Result::ok) {
                    match Said::read(&line) {
                        Some(Said::Progress(part)) => f((part * 100.0) as f32),
                        Some(Said::Done) => result = Ok(()),
                        Some(Said::Failed(why)) => result = Err(why),
                        None => {}
                    }
                }
                child.wait()?;
                result?;
                f(100.0);
                Ok(())
            }
            OperationKind::Uninstall { purge_data } => {
                f(20.0);
                let out = Command::new("busctl")
                    .args(["--user", "call", "org.ultima.Secpak", "/org/ultima/Secpak", "org.ultima.Secpak", "Uninstall", "sb"])
                    .arg(format!("android:{package}"))
                    .arg(super::bottle::keep_data_flag(purge_data))
                    .output()
                    .map_err(|e| format!("The app could not be removed: {e}"))?;
                if !out.status.success() {
                    return Err(format!("The app could not be removed: {}", String::from_utf8_lossy(&out.stderr).trim()).into());
                }
                f(100.0);
                Ok(())
            }
            _ => Err("This cannot be done with Android apps.".into()),
        }
    }
}
