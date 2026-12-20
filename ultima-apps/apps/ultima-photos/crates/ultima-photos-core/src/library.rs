//! The photo library: photos, sidebar views, search and sidebar counts.

use crate::exif_info::DateSource;
use crate::metadata::UltimaMetadata;
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Photo {
    pub path: PathBuf,
    pub file_name: String,
    pub taken: NaiveDateTime,
    pub date_source: DateSource,
    /// Folder relative to the library root, `/`-separated (`Trips/Venice`). `None` for
    /// photos directly in the root.
    pub album: Option<String>,
    pub camera: Option<String>,
    pub gps: Option<(f64, f64)>,
    pub meta: UltimaMetadata,
}

impl Photo {
    /// Case-insensitive match of every word of `query` against the file name, people, place,
    /// tags, objects, summary, season, album and camera.
    pub fn matches_query(&self, query: &str) -> bool {
        let words: Vec<String> = query
            .split_whitespace()
            .map(|w| w.to_lowercase())
            .collect();
        if words.is_empty() {
            return true;
        }
        let mut haystack = String::new();
        let mut push = |s: &str| {
            haystack.push_str(&s.to_lowercase());
            haystack.push('\n');
        };
        push(&self.file_name);
        self.meta.people.iter().for_each(|s| push(s));
        self.meta.tags.iter().for_each(|s| push(s));
        self.meta.objects.iter().for_each(|s| push(s));
        if let Some(s) = &self.meta.location {
            push(s);
        }
        if let Some(s) = &self.meta.summary {
            push(s);
        }
        if let Some(s) = &self.meta.season {
            push(s);
        }
        if let Some(s) = &self.album {
            push(s);
        }
        if let Some(s) = &self.camera {
            push(s);
        }
        words.iter().all(|w| haystack.contains(w.as_str()))
    }

    /// Last component of the album folder (`Trips/Venice` gives `Venice`).
    pub fn folder_name(&self) -> Option<&str> {
        self.album
            .as_deref()
            .and_then(|a| a.rsplit('/').next())
            .filter(|s| !s.is_empty())
    }

    pub fn in_album(&self, album: &str) -> bool {
        match &self.album {
            Some(a) => a == album || a.starts_with(&format!("{album}/")),
            None => false,
        }
    }
}

/// What the sidebar has selected.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "view", content = "value", rename_all = "snake_case")]
pub enum View {
    Timeline,
    Favorites,
    /// All photos with at least one recognised face.
    People,
    Person(String),
    /// All photos with a place.
    Places,
    Place(String),
    /// All photos inside a folder.
    Albums,
    /// A folder and its sub-folders.
    Album(String),
    Object(String),
}

impl View {
    pub fn title(&self) -> String {
        match self {
            View::Timeline => "Timeline".into(),
            View::Favorites => "Favorites".into(),
            View::People => "People & Faces".into(),
            View::Person(p) => p.clone(),
            View::Places => "Places".into(),
            View::Place(p) => p.clone(),
            View::Albums => "Albums".into(),
            View::Album(a) => a.rsplit('/').next().unwrap_or(a).to_string(),
            View::Object(o) => o.clone(),
        }
    }

    pub fn includes(&self, photo: &Photo) -> bool {
        match self {
            View::Timeline => true,
            View::Favorites => photo.meta.favorite,
            View::People => !photo.meta.people.is_empty(),
            View::Person(name) => photo.meta.people.iter().any(|p| p.eq_ignore_ascii_case(name)),
            View::Places => photo.meta.location.is_some(),
            View::Place(place) => photo
                .meta
                .location
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case(place)),
            View::Albums => photo.album.is_some(),
            View::Album(album) => photo.in_album(album),
            View::Object(obj) => photo.meta.objects.iter().any(|o| o.eq_ignore_ascii_case(obj)),
        }
    }
}

/// A sidebar entry with a count, e.g. `dog (14)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub label: String,
    pub count: usize,
}

/// A folder in the Albums tree. `path` is relative to the library root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumNode {
    pub path: String,
    pub name: String,
    /// 0 for top-level folders.
    pub depth: usize,
    /// Photos in this folder and its sub-folders.
    pub count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub roots: Vec<PathBuf>,
    /// Newest first.
    pub photos: Vec<Photo>,
}

impl Library {
    pub fn new(roots: Vec<PathBuf>, mut photos: Vec<Photo>) -> Self {
        sort_newest_first(&mut photos);
        Self { roots, photos }
    }

    pub fn len(&self) -> usize {
        self.photos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.photos.is_empty()
    }

    /// Photos in `view` matching `query`, newest first.
    pub fn filter(&self, view: &View, query: &str) -> Vec<&Photo> {
        self.photos
            .iter()
            .filter(|p| view.includes(p) && p.matches_query(query))
            .collect()
    }

    pub fn find(&self, path: &Path) -> Option<&Photo> {
        self.photos.iter().find(|p| p.path == path)
    }

    pub fn find_mut(&mut self, path: &Path) -> Option<&mut Photo> {
        self.photos.iter_mut().find(|p| p.path == path)
    }

    pub fn favorites_count(&self) -> usize {
        self.photos.iter().filter(|p| p.meta.favorite).count()
    }

    /// Photos the Phase 4 indexer has described (faces, objects, places or tags).
    pub fn indexed_count(&self) -> usize {
        self.photos.iter().filter(|p| p.meta.has_index_data()).count()
    }

    /// YOLO object tags with counts, most frequent first.
    pub fn object_counts(&self) -> Vec<Count> {
        count_labels(self.photos.iter().flat_map(|p| p.meta.objects.iter().map(String::as_str)))
    }

    pub fn people_counts(&self) -> Vec<Count> {
        count_labels(self.photos.iter().flat_map(|p| p.meta.people.iter().map(String::as_str)))
    }

    pub fn place_counts(&self) -> Vec<Count> {
        count_labels(self.photos.iter().filter_map(|p| p.meta.location.as_deref()))
    }

    /// The folder tree, depth-first and sorted by name, with counts that include sub-folders.
    pub fn albums(&self) -> Vec<AlbumNode> {
        use std::collections::BTreeMap;
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for album in self.photos.iter().filter_map(|p| p.album.as_deref()) {
            let mut prefix = String::new();
            for part in album.split('/').filter(|s| !s.is_empty()) {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                *counts.entry(prefix.clone()).or_default() += 1;
            }
        }
        // Sort so that a folder comes right before its children: compare path components.
        let mut nodes: Vec<AlbumNode> = counts
            .into_iter()
            .map(|(path, count)| AlbumNode {
                name: path.rsplit('/').next().unwrap_or(&path).to_string(),
                depth: path.matches('/').count(),
                path,
                count,
            })
            .collect();
        nodes.sort_by(|a, b| {
            let ka: Vec<String> = a.path.split('/').map(str::to_lowercase).collect();
            let kb: Vec<String> = b.path.split('/').map(str::to_lowercase).collect();
            ka.cmp(&kb)
        });
        nodes
    }

    /// Sets the favourite flag in memory. Persisting it is the caller's job.
    pub fn set_favorite(&mut self, path: &Path, favorite: bool) -> bool {
        match self.find_mut(path) {
            Some(p) => {
                p.meta.favorite = favorite;
                true
            }
            None => false,
        }
    }
}

pub fn sort_newest_first(photos: &mut [Photo]) {
    photos.sort_by(|a, b| b.taken.cmp(&a.taken).then_with(|| a.path.cmp(&b.path)));
}

/// Counts labels case-insensitively; the first spelling seen is shown. Sorted by count
/// (descending), then label.
pub fn count_labels<'a>(labels: impl Iterator<Item = &'a str>) -> Vec<Count> {
    let mut counts: Vec<Count> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for label in labels {
        let key = label.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        match index.get(&key) {
            Some(&i) => counts[i].count += 1,
            None => {
                index.insert(key, counts.len());
                counts.push(Count {
                    label: label.trim().to_string(),
                    count: 1,
                });
            }
        }
    }
    counts.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    counts
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::NaiveDate;

    pub(crate) fn photo(name: &str, date: (i32, u32, u32), album: Option<&str>) -> Photo {
        Photo {
            path: PathBuf::from(format!("/home/alex/Pictures/{}{name}", album.map(|a| format!("{a}/")).unwrap_or_default())),
            file_name: name.into(),
            taken: NaiveDate::from_ymd_opt(date.0, date.1, date.2)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
            date_source: DateSource::Exif,
            album: album.map(String::from),
            camera: None,
            gps: None,
            meta: UltimaMetadata::default(),
        }
    }

    fn sample() -> Library {
        let mut a = photo("a.jpg", (2026, 7, 12), Some("Trips/Venice"));
        a.meta.objects = vec!["dog".into(), "surfboard".into()];
        a.meta.people = vec!["Alex".into()];
        a.meta.location = Some("Venice Beach, CA".into());
        a.meta.favorite = true;
        let mut b = photo("b.jpg", (2026, 7, 13), Some("Trips"));
        b.meta.objects = vec!["Dog".into(), "car".into()];
        b.meta.location = Some("venice beach, ca".into());
        let mut c = photo("c.jpg", (2025, 1, 1), None);
        c.meta.objects = vec!["bolt".into()];
        c.meta.people = vec!["Sam".into(), "alex".into()];
        c.camera = Some("Pixel 9".into());
        Library::new(vec![PathBuf::from("/home/alex/Pictures")], vec![c, a, b])
    }

    #[test]
    fn library_is_sorted_newest_first() {
        let lib = sample();
        let names: Vec<&str> = lib.photos.iter().map(|p| p.file_name.as_str()).collect();
        assert_eq!(names, vec!["b.jpg", "a.jpg", "c.jpg"]);
    }

    #[test]
    fn views_filter_photos() {
        let lib = sample();
        let names = |v: View| -> Vec<String> {
            lib.filter(&v, "").iter().map(|p| p.file_name.clone()).collect()
        };
        assert_eq!(names(View::Timeline).len(), 3);
        assert_eq!(names(View::Favorites), vec!["a.jpg"]);
        assert_eq!(names(View::People), vec!["a.jpg", "c.jpg"]);
        assert_eq!(names(View::Person("ALEX".into())), vec!["a.jpg", "c.jpg"]);
        assert_eq!(names(View::Places), vec!["b.jpg", "a.jpg"]);
        assert_eq!(names(View::Place("Venice Beach, CA".into())), vec!["b.jpg", "a.jpg"]);
        assert_eq!(names(View::Albums), vec!["b.jpg", "a.jpg"]);
        // An album includes its sub-albums, but not folders that merely share a prefix.
        assert_eq!(names(View::Album("Trips".into())), vec!["b.jpg", "a.jpg"]);
        assert_eq!(names(View::Album("Trips/Venice".into())), vec!["a.jpg"]);
        assert_eq!(names(View::Album("Trip".into())), Vec::<String>::new());
        assert_eq!(names(View::Object("dog".into())), vec!["b.jpg", "a.jpg"]);
    }

    #[test]
    fn search_matches_every_word_across_fields() {
        let lib = sample();
        let hits = |q: &str| -> Vec<String> {
            lib.filter(&View::Timeline, q).iter().map(|p| p.file_name.clone()).collect()
        };
        assert_eq!(hits("venice dog"), vec!["b.jpg", "a.jpg"]);
        assert_eq!(hits("sam"), vec!["c.jpg"]);
        assert_eq!(hits("pixel"), vec!["c.jpg"]);
        assert_eq!(hits("surfboard alex"), vec!["a.jpg"]);
        assert_eq!(hits("  "), vec!["b.jpg", "a.jpg", "c.jpg"]);
        assert!(hits("giraffe").is_empty());
    }

    #[test]
    fn sidebar_counts() {
        let lib = sample();
        assert_eq!(
            lib.object_counts(),
            vec![
                Count { label: "Dog".into(), count: 2 },
                Count { label: "bolt".into(), count: 1 },
                Count { label: "car".into(), count: 1 },
                Count { label: "surfboard".into(), count: 1 },
            ]
        );
        assert_eq!(
            lib.people_counts(),
            vec![
                Count { label: "Alex".into(), count: 2 },
                Count { label: "Sam".into(), count: 1 },
            ]
        );
        assert_eq!(
            lib.place_counts(),
            vec![Count { label: "venice beach, ca".into(), count: 2 }]
        );
        assert_eq!(lib.favorites_count(), 1);
        assert_eq!(lib.indexed_count(), 3);
    }

    #[test]
    fn album_tree_counts_include_sub_folders() {
        let mut lib = sample();
        lib.photos.push(photo("d.jpg", (2024, 3, 3), Some("Family")));
        lib.photos.push(photo("e.jpg", (2024, 3, 3), Some("Trips/Alps")));
        let albums = lib.albums();
        let flat: Vec<(&str, usize, usize)> = albums
            .iter()
            .map(|a| (a.path.as_str(), a.depth, a.count))
            .collect();
        assert_eq!(
            flat,
            vec![
                ("Family", 0, 1),
                ("Trips", 0, 3),
                ("Trips/Alps", 1, 1),
                ("Trips/Venice", 1, 1),
            ]
        );
        assert_eq!(albums[3].name, "Venice");
    }

    #[test]
    fn favorites_toggle_in_memory() {
        let mut lib = sample();
        let path = lib.photos[2].path.clone();
        assert!(lib.set_favorite(&path, true));
        assert_eq!(lib.favorites_count(), 2);
        assert!(!lib.set_favorite(Path::new("/nope.jpg"), true));
    }

    #[test]
    fn view_serializes_for_automation() {
        let json = serde_json::to_string(&View::Object("dog".into())).unwrap();
        assert_eq!(json, r#"{"view":"object","value":"dog"}"#);
        let back: View = serde_json::from_str(r#"{"view":"timeline"}"#).unwrap();
        assert_eq!(back, View::Timeline);
    }
}
