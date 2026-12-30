//! Android apps in the Store: what the program that knows them (`ultima-androidbox`) has to say, in the
//! words that the Store shows.

use std::path::Path;
pub use ultima_security_core::android::{App, Catalog, GROUPS, Installed, SOURCE, TESTED, Tested, Verdict, catalog_file, in_group, installed};

/// Where an app stands in the list: first what is known to work, and in there what is newest.
pub fn place(verdict: Verdict, updated: i64) -> i64 {
    let days = updated.max(0) / 86400;
    match verdict {
        Verdict::First(n) => n as i64,
        Verdict::Good => 1_000_000 - days,
        Verdict::Unknown => 2_000_000 - days,
        Verdict::Bad => 3_000_000 - days,
    }
}

/// Was it tried, and does it open?
pub fn is_tested(place: i64) -> bool {
    place < 1_000_000
}

/// The apps to show: not the ones that do not open.
pub fn shown(catalog: Catalog, tested: &Path) -> Vec<(App, i64)> {
    let tested = Tested::load(tested);
    let verdicts = tested.verdicts();
    let mut all: Vec<(App, i64)> = catalog
        .apps
        .into_iter()
        .filter_map(|a| {
            let v = verdicts.get(a.package.as_str()).copied().unwrap_or(Verdict::Unknown);
            (v != Verdict::Bad).then(|| {
                let at = place(v, a.updated);
                (a, at)
            })
        })
        .collect();
    all.sort_by_key(|(_, at)| *at);
    all
}

/// One line of what `ultima-androidbox get` says.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// Between 0 and 1
    Progress(f64),
    Done,
    Failed(String),
}

impl Said {
    pub fn read(line: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        if let Some(part) = v["progress"].as_f64() {
            return Some(Self::Progress(part.clamp(0.0, 1.0)));
        }
        Some(if v["ok"].as_bool()? { Self::Done } else { Self::Failed(v["message"].as_str().unwrap_or_default().to_string()) })
    }
}

/// What somebody should know before installing it.
pub fn warning(id: &str) -> Option<&'static str> {
    Some(match id {
        "Ads" => "Shows advertising.",
        "Tracking" => "Reports what you do in it to its makers or to others.",
        "NonFreeNet" => "Needs an online service that is not free software.",
        "TetheredNet" => "Works only with one certain online service.",
        "NonFreeAdd" => "Recommends extras that are not free software.",
        "NonFreeDep" => "Needs another program that is not free software.",
        "NonFreeAssets" => "Contains pictures or sounds with a restricted licence.",
        "NoSourceSince" => "Its source code is no longer available, so there will be no newer version.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_helper() {
        assert_eq!(Said::read(r#"{"progress":0.25}"#), Some(Said::Progress(0.25)));
        assert_eq!(Said::read(r#"{"ok":true,"package":"a.b"}"#), Some(Said::Done));
        assert_eq!(Said::read(r#"{"ok":false,"message":"No."}"#), Some(Said::Failed("No.".into())));
        assert_eq!((Said::read("noise"), Said::read("{}")), (None, None));
    }

    #[test]
    fn what_works_comes_first() {
        let dir = std::env::temp_dir().join(format!("ultima_store_android_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tested.json");
        std::fs::write(&file, r#"{"first":["c.c"],"good":["b.b","c.c"],"bad":["d.d"]}"#).unwrap();
        let app = |p: &str, days: i64| App { package: p.into(), updated: days * 86400, ..App::default() };
        let list = |f: &Path| shown(Catalog { apps: vec![app("a.a", 900), app("b.b", 1), app("c.c", 2), app("d.d", 3), app("e.e", 950)], ..Catalog::default() }, f);
        let names = |l: &[(App, i64)]| l.iter().map(|(a, _)| a.package.clone()).collect::<Vec<_>>();
        let l = list(&file);
        assert_eq!(names(&l), ["c.c", "b.b", "e.e", "a.a"]);
        assert!(is_tested(l[1].1) && !is_tested(l[2].1));
        assert_eq!(names(&list(Path::new("/nothing/here"))).len(), 5);
        assert!(warning("Ads").is_some() && warning("Else").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
