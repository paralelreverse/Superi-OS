//! Chronological, location-grouped sections for the photo grid
//! (`July 2026 · Venice Beach, CA`).
//!
//! Photos are split by period (year, month or day), newest first. Inside a period they are
//! split by place: the indexer's `user.ultima.location`, or, when that is missing, the
//! photo's folder. Places are ordered by their newest photo.

use crate::library::Photo;
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    Years,
    #[default]
    Months,
    Days,
}

impl Granularity {
    pub const ALL: [Granularity; 3] = [Granularity::Years, Granularity::Months, Granularity::Days];

    pub fn label(self) -> &'static str {
        match self {
            Granularity::Years => "Years",
            Granularity::Months => "Months",
            Granularity::Days => "Days",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "years" | "year" => Some(Granularity::Years),
            "months" | "month" => Some(Granularity::Months),
            "days" | "day" => Some(Granularity::Days),
            _ => None,
        }
    }

    /// First day of the period that contains `date`.
    pub fn period_start(self, date: NaiveDate) -> NaiveDate {
        let (y, m, d) = match self {
            Granularity::Years => (date.year(), 1, 1),
            Granularity::Months => (date.year(), date.month(), 1),
            Granularity::Days => (date.year(), date.month(), date.day()),
        };
        NaiveDate::from_ymd_opt(y, m, d).unwrap_or(date)
    }

    pub fn period_label(self, start: NaiveDate) -> String {
        match self {
            Granularity::Years => start.format("%Y").to_string(),
            Granularity::Months => start.format("%B %Y").to_string(),
            Granularity::Days => start.format("%A, %-d %B %Y").to_string(),
        }
    }
}

/// Where a group's photos were taken.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum GroupPlace {
    /// From `user.ultima.location`.
    Location(String),
    /// No location metadata: the photo's folder name stands in.
    Folder(String),
    Unknown,
}

impl GroupPlace {
    pub fn of(photo: &Photo) -> Self {
        if let Some(loc) = photo.meta.location.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return GroupPlace::Location(loc.to_string());
        }
        match photo.folder_name() {
            Some(folder) => GroupPlace::Folder(folder.to_string()),
            None => GroupPlace::Unknown,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            GroupPlace::Location(s) | GroupPlace::Folder(s) => Some(s),
            GroupPlace::Unknown => None,
        }
    }

    /// Case-insensitive key, so `Venice Beach, CA` and `venice beach, ca` share a group.
    fn key(&self) -> (u8, String) {
        match self {
            GroupPlace::Location(s) => (0, s.to_lowercase()),
            GroupPlace::Folder(s) => (1, s.to_lowercase()),
            GroupPlace::Unknown => (2, String::new()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoGroup {
    pub period_start: NaiveDate,
    pub place: GroupPlace,
    /// `July 2026 · Venice Beach, CA`
    pub title: String,
    /// Indices into the slice given to [`group_photos`], newest first.
    pub items: Vec<usize>,
}

/// Groups `photos` (any order) into dated, place-split sections, newest first.
pub fn group_photos(photos: &[&Photo], granularity: Granularity) -> Vec<PhotoGroup> {
    let mut order: Vec<usize> = (0..photos.len()).collect();
    // Newest first; ties keep a stable order by path so the grid does not shuffle.
    order.sort_by(|&a, &b| {
        photos[b]
            .taken
            .cmp(&photos[a].taken)
            .then_with(|| photos[a].path.cmp(&photos[b].path))
    });

    let mut groups: Vec<PhotoGroup> = Vec::new();
    // Groups of the period being filled start at this index.
    let mut period_first_group = 0;
    let mut current_period: Option<NaiveDate> = None;

    for idx in order {
        let photo = photos[idx];
        let period = granularity.period_start(photo.taken.date());
        if current_period != Some(period) {
            current_period = Some(period);
            period_first_group = groups.len();
        }
        let place = GroupPlace::of(photo);
        let key = place.key();
        match groups[period_first_group..]
            .iter_mut()
            .find(|g| g.place.key() == key)
        {
            Some(group) => group.items.push(idx),
            None => {
                let period_label = granularity.period_label(period);
                let title = match place.label() {
                    Some(place_label) => format!("{period_label} · {place_label}"),
                    None => period_label,
                };
                groups.push(PhotoGroup {
                    period_start: period,
                    place,
                    title,
                    items: vec![idx],
                });
            }
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::tests::photo;
    use chrono::NaiveDateTime;

    fn at(p: &mut Photo, y: i32, m: u32, d: u32, h: u32) {
        p.taken = NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, 0, 0)
            .unwrap();
    }

    fn located(name: &str, date: (i32, u32, u32), hour: u32, location: Option<&str>, album: Option<&str>) -> Photo {
        let mut p = photo(name, date, album);
        at(&mut p, date.0, date.1, date.2, hour);
        p.meta.location = location.map(String::from);
        p
    }

    fn titles(groups: &[PhotoGroup]) -> Vec<&str> {
        groups.iter().map(|g| g.title.as_str()).collect()
    }

    fn names<'a>(photos: &[&'a Photo], group: &PhotoGroup) -> Vec<&'a str> {
        group.items.iter().map(|&i| photos[i].file_name.as_str()).collect()
    }

    #[test]
    fn groups_by_month_then_location() {
        let ps = [
            located("venice1.jpg", (2026, 7, 12), 10, Some("Venice Beach, CA"), None),
            located("santa.jpg", (2026, 7, 14), 9, Some("Santa Monica, CA"), None),
            located("venice2.jpg", (2026, 7, 15), 18, Some("venice beach, ca"), None),
            located("prague.jpg", (2026, 6, 2), 12, Some("Prague"), None),
        ];
        let refs: Vec<&Photo> = ps.iter().collect();
        let groups = group_photos(&refs, Granularity::Months);
        // Venice's newest photo (15 July) is newer than Santa Monica's (14 July), so it comes
        // first, and both Venice photos share a group despite the different spelling.
        assert_eq!(
            titles(&groups),
            vec![
                "July 2026 · venice beach, ca",
                "July 2026 · Santa Monica, CA",
                "June 2026 · Prague",
            ]
        );
        assert_eq!(names(&refs, &groups[0]), vec!["venice2.jpg", "venice1.jpg"]);
        assert_eq!(groups[0].period_start, NaiveDate::from_ymd_opt(2026, 7, 1).unwrap());
    }

    #[test]
    fn falls_back_to_folders_then_date_only() {
        let ps = [
            located("a.jpg", (2026, 3, 1), 12, None, Some("Trips/Alps")),
            located("b.jpg", (2026, 3, 2), 12, None, None),
            located("c.jpg", (2026, 3, 3), 12, Some("Zermatt"), Some("Trips/Alps")),
        ];
        let refs: Vec<&Photo> = ps.iter().collect();
        let groups = group_photos(&refs, Granularity::Months);
        assert_eq!(
            titles(&groups),
            vec!["March 2026 · Zermatt", "March 2026", "March 2026 · Alps"]
        );
        assert_eq!(groups[1].place, GroupPlace::Unknown);
        assert_eq!(groups[2].place, GroupPlace::Folder("Alps".into()));
    }

    #[test]
    fn granularities_change_the_period() {
        let ps = [
            located("a.jpg", (2026, 7, 12), 10, Some("Venice Beach, CA"), None),
            located("b.jpg", (2026, 7, 13), 10, Some("Venice Beach, CA"), None),
            located("c.jpg", (2026, 1, 5), 10, Some("Venice Beach, CA"), None),
            located("d.jpg", (2025, 12, 31), 23, Some("Venice Beach, CA"), None),
        ];
        let refs: Vec<&Photo> = ps.iter().collect();

        let years = group_photos(&refs, Granularity::Years);
        assert_eq!(titles(&years), vec!["2026 · Venice Beach, CA", "2025 · Venice Beach, CA"]);
        assert_eq!(names(&refs, &years[0]), vec!["b.jpg", "a.jpg", "c.jpg"]);

        let months = group_photos(&refs, Granularity::Months);
        assert_eq!(months.len(), 3);

        let days = group_photos(&refs, Granularity::Days);
        assert_eq!(
            titles(&days),
            vec![
                "Monday, 13 July 2026 · Venice Beach, CA",
                "Sunday, 12 July 2026 · Venice Beach, CA",
                "Monday, 5 January 2026 · Venice Beach, CA",
                "Wednesday, 31 December 2025 · Venice Beach, CA",
            ]
        );
    }

    #[test]
    fn same_place_in_different_periods_gets_separate_groups() {
        let ps = [
            located("a.jpg", (2026, 7, 1), 10, Some("Prague"), None),
            located("b.jpg", (2026, 6, 30), 10, Some("Brno"), None),
            located("c.jpg", (2026, 6, 29), 10, Some("Prague"), None),
        ];
        let refs: Vec<&Photo> = ps.iter().collect();
        let groups = group_photos(&refs, Granularity::Months);
        assert_eq!(
            titles(&groups),
            vec!["July 2026 · Prague", "June 2026 · Brno", "June 2026 · Prague"]
        );
    }

    #[test]
    fn every_photo_lands_in_exactly_one_group() {
        let mut ps = Vec::new();
        for i in 0..50u32 {
            let loc = ["Prague", "Brno", "Venice Beach, CA"][(i % 3) as usize];
            let album = if i % 4 == 0 { Some("Misc") } else { None };
            let location = if i % 5 == 0 { None } else { Some(loc) };
            ps.push(located(&format!("{i}.jpg"), (2026, 1 + i % 12, 1 + i % 28), i % 24, location, album));
        }
        let refs: Vec<&Photo> = ps.iter().collect();
        for g in Granularity::ALL {
            let groups = group_photos(&refs, g);
            let mut seen: Vec<usize> = groups.iter().flat_map(|g| g.items.clone()).collect();
            seen.sort_unstable();
            assert_eq!(seen, (0..50).collect::<Vec<_>>());
            // Groups are in non-increasing period order.
            assert!(groups.windows(2).all(|w| w[0].period_start >= w[1].period_start));
            // Items inside a group are newest first.
            for group in &groups {
                let times: Vec<NaiveDateTime> = group.items.iter().map(|&i| refs[i].taken).collect();
                assert!(times.windows(2).all(|w| w[0] >= w[1]));
            }
        }
    }

    #[test]
    fn empty_input_gives_no_groups() {
        assert!(group_photos(&[], Granularity::Days).is_empty());
    }

    #[test]
    fn parses_granularity_names() {
        assert_eq!(Granularity::parse("Days"), Some(Granularity::Days));
        assert_eq!(Granularity::parse(" month "), Some(Granularity::Months));
        assert_eq!(Granularity::parse("weeks"), None);
        assert_eq!(Granularity::default(), Granularity::Months);
    }
}
