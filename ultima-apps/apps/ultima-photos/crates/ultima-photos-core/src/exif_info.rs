//! Capture date, camera and GPS position from EXIF, with fallbacks for photos that have
//! no EXIF date: a date in the file name (`IMG_20260712_143200.jpg`), then the file's
//! modification time.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

/// Where a photo's date came from, shown in the UI so a wrong date can be explained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateSource {
    Exif,
    FileName,
    Modified,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExifInfo {
    pub taken: Option<NaiveDateTime>,
    pub camera: Option<String>,
    /// Decimal degrees, (latitude, longitude).
    pub gps: Option<(f64, f64)>,
}

/// Reads the EXIF block of a JPEG, TIFF, HEIF, PNG or WebP file. `None` when there is none.
pub fn read_exif(path: &Path) -> Option<ExifInfo> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let data = exif::Reader::new().read_from_container(&mut reader).ok()?;

    let ascii = |tag: exif::Tag| -> Option<String> {
        let field = data.get_field(tag, exif::In::PRIMARY)?;
        match &field.value {
            exif::Value::Ascii(parts) => parts
                .first()
                .map(|b| String::from_utf8_lossy(b).trim_matches(['\0', ' ']).to_string())
                .filter(|s| !s.is_empty()),
            _ => None,
        }
    };

    let taken = [
        exif::Tag::DateTimeOriginal,
        exif::Tag::DateTimeDigitized,
        exif::Tag::DateTime,
    ]
    .into_iter()
    .find_map(|tag| ascii(tag).and_then(|s| parse_exif_datetime(&s)));

    let camera = camera_label(ascii(exif::Tag::Make).as_deref(), ascii(exif::Tag::Model).as_deref());

    let rationals = |tag: exif::Tag| -> Option<[f64; 3]> {
        let field = data.get_field(tag, exif::In::PRIMARY)?;
        match &field.value {
            exif::Value::Rational(v) if v.len() >= 3 => {
                Some([v[0].to_f64(), v[1].to_f64(), v[2].to_f64()])
            }
            _ => None,
        }
    };
    let gps = match (
        rationals(exif::Tag::GPSLatitude),
        ascii(exif::Tag::GPSLatitudeRef),
        rationals(exif::Tag::GPSLongitude),
        ascii(exif::Tag::GPSLongitudeRef),
    ) {
        (Some(lat), lat_ref, Some(lon), lon_ref) => {
            let lat = dms_to_decimal(lat, lat_ref.as_deref().unwrap_or("N"));
            let lon = dms_to_decimal(lon, lon_ref.as_deref().unwrap_or("E"));
            valid_coordinates(lat, lon).then_some((lat, lon))
        }
        _ => None,
    };

    Some(ExifInfo { taken, camera, gps })
}

/// Parses EXIF `YYYY:MM:DD HH:MM:SS`. Also accepts `-` date separators, a `T` and trailing
/// sub-seconds or offsets. All-zero placeholder dates give `None`.
pub fn parse_exif_datetime(raw: &str) -> Option<NaiveDateTime> {
    let s = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if s.len() < 10 {
        return None;
    }
    let date_part = s.get(..10)?.replace(':', "-");
    let date = NaiveDate::parse_from_str(&date_part, "%Y-%m-%d").ok()?;
    let time = s
        .get(11..19)
        .and_then(|t| NaiveTime::parse_from_str(t, "%H:%M:%S").ok())
        .unwrap_or(NaiveTime::MIN);
    Some(date.and_time(time))
}

/// Finds a capture date in common camera and phone file names:
/// `IMG_20260712_143200.jpg`, `PXL_20260712_143200123.jpg`, `20260712_143200.heic`,
/// `Screenshot_2026-07-12-14-32-00.png`, `2026-07-12 14.32.00.jpg`, `WhatsApp Image 2026-07-12 at 14.32.00.jpeg`.
pub fn date_from_file_name(name: &str) -> Option<NaiveDateTime> {
    let digits: Vec<(usize, u8)> = name
        .bytes()
        .enumerate()
        .filter(|(_, b)| b.is_ascii_digit())
        .collect();
    // Try every start position: the first 8 digits that form a plausible date win, and the
    // next 6 digits (if any, close behind) form the time.
    for start in 0..digits.len() {
        if digits.len() - start < 8 {
            break;
        }
        // The 8 date digits must be close together (separators of at most one char).
        let span = digits[start + 7].0 - digits[start].0;
        if span > 9 {
            continue;
        }
        // Do not start in the middle of a longer number (e.g. a counter like 1234520260712).
        if start > 0 && digits[start - 1].0 + 1 == digits[start].0 && span == 7 {
            continue;
        }
        let num = |from: usize, len: usize| -> u32 {
            digits[from..from + len]
                .iter()
                .fold(0u32, |acc, (_, d)| acc * 10 + u32::from(d - b'0'))
        };
        let (y, m, d) = (num(start, 4), num(start + 4, 2), num(start + 6, 2));
        if !(1990..=2100).contains(&y) {
            continue;
        }
        let Some(date) = NaiveDate::from_ymd_opt(y as i32, m, d) else {
            continue;
        };
        let time = if digits.len() - start >= 14
            && digits[start + 8].0 - digits[start + 7].0 <= 5
            && digits[start + 13].0 - digits[start + 8].0 <= 12
        {
            NaiveTime::from_hms_opt(num(start + 8, 2), num(start + 10, 2), num(start + 12, 2))
        } else {
            None
        };
        return Some(date.and_time(time.unwrap_or(NaiveTime::MIN)));
    }
    None
}

/// File modification time as local time.
pub fn modified_time(path: &Path) -> Option<NaiveDateTime> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let dt: DateTime<Local> = modified.into();
    Some(dt.naive_local())
}

/// Picks the best date: EXIF, then file name, then modification time.
pub fn resolve_date(
    exif_taken: Option<NaiveDateTime>,
    file_name: &str,
    modified: Option<NaiveDateTime>,
) -> (NaiveDateTime, DateSource) {
    if let Some(t) = exif_taken {
        return (t, DateSource::Exif);
    }
    if let Some(t) = date_from_file_name(file_name) {
        return (t, DateSource::FileName);
    }
    (
        modified.unwrap_or(DateTime::UNIX_EPOCH.naive_utc()),
        DateSource::Modified,
    )
}

/// `Canon` + `Canon EOS R6` gives `Canon EOS R6`; `Apple` + `iPhone 15` gives `Apple iPhone 15`.
pub fn camera_label(make: Option<&str>, model: Option<&str>) -> Option<String> {
    let make = make.map(str::trim).filter(|s| !s.is_empty());
    let model = model.map(str::trim).filter(|s| !s.is_empty());
    match (make, model) {
        (Some(make), Some(model)) => {
            let first_word = make.split_whitespace().next().unwrap_or(make);
            if model.to_lowercase().starts_with(&first_word.to_lowercase()) {
                Some(model.to_string())
            } else {
                Some(format!("{first_word} {model}"))
            }
        }
        (None, Some(model)) => Some(model.to_string()),
        (Some(make), None) => Some(make.to_string()),
        (None, None) => None,
    }
}

fn dms_to_decimal(dms: [f64; 3], reference: &str) -> f64 {
    let value = dms[0] + dms[1] / 60.0 + dms[2] / 3600.0;
    match reference.trim().chars().next() {
        Some('S') | Some('s') | Some('W') | Some('w') => -value,
        _ => value,
    }
}

fn valid_coordinates(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
        && !(lat == 0.0 && lon == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, mi, s)
            .unwrap()
    }

    #[test]
    fn parses_exif_datetimes() {
        assert_eq!(parse_exif_datetime("2026:07:12 14:32:00"), Some(dt(2026, 7, 12, 14, 32, 0)));
        assert_eq!(parse_exif_datetime("2026:07:12 14:32:00\0"), Some(dt(2026, 7, 12, 14, 32, 0)));
        assert_eq!(parse_exif_datetime("2026-07-12T14:32:00+02:00"), Some(dt(2026, 7, 12, 14, 32, 0)));
        assert_eq!(parse_exif_datetime("2026:07:12"), Some(dt(2026, 7, 12, 0, 0, 0)));
        assert_eq!(parse_exif_datetime("0000:00:00 00:00:00"), None);
        assert_eq!(parse_exif_datetime("    "), None);
    }

    #[test]
    fn finds_dates_in_file_names() {
        assert_eq!(date_from_file_name("IMG_20260712_143200.jpg"), Some(dt(2026, 7, 12, 14, 32, 0)));
        assert_eq!(date_from_file_name("PXL_20260712_143200123.jpg"), Some(dt(2026, 7, 12, 14, 32, 0)));
        assert_eq!(
            date_from_file_name("Screenshot_2026-07-12-14-32-00.png"),
            Some(dt(2026, 7, 12, 14, 32, 0))
        );
        assert_eq!(date_from_file_name("2026-07-12 14.32.00.jpg"), Some(dt(2026, 7, 12, 14, 32, 0)));
        assert_eq!(
            date_from_file_name("WhatsApp Image 2026-07-12 at 14.32.00.jpeg"),
            Some(dt(2026, 7, 12, 14, 32, 0))
        );
        assert_eq!(date_from_file_name("venice_2026-07-12.jpg"), Some(dt(2026, 7, 12, 0, 0, 0)));
        assert_eq!(date_from_file_name("DSC_0042.JPG"), None);
        assert_eq!(date_from_file_name("holiday.png"), None);
        // Not a valid month.
        assert_eq!(date_from_file_name("IMG_20261340_000000.jpg"), None);
    }

    #[test]
    fn date_resolution_order() {
        let exif = Some(dt(2025, 1, 2, 3, 4, 5));
        let modified = Some(dt(2026, 12, 1, 0, 0, 0));
        assert_eq!(
            resolve_date(exif, "IMG_20260712_143200.jpg", modified),
            (dt(2025, 1, 2, 3, 4, 5), DateSource::Exif)
        );
        assert_eq!(
            resolve_date(None, "IMG_20260712_143200.jpg", modified),
            (dt(2026, 7, 12, 14, 32, 0), DateSource::FileName)
        );
        assert_eq!(
            resolve_date(None, "DSC_0042.JPG", modified),
            (dt(2026, 12, 1, 0, 0, 0), DateSource::Modified)
        );
    }

    #[test]
    fn camera_labels_drop_repeated_make() {
        assert_eq!(camera_label(Some("Canon"), Some("Canon EOS R6")).as_deref(), Some("Canon EOS R6"));
        assert_eq!(camera_label(Some("Apple"), Some("iPhone 15 Pro")).as_deref(), Some("Apple iPhone 15 Pro"));
        assert_eq!(
            camera_label(Some("NIKON CORPORATION"), Some("NIKON Z 6_2")).as_deref(),
            Some("NIKON Z 6_2")
        );
        assert_eq!(camera_label(None, Some("Pixel 9")).as_deref(), Some("Pixel 9"));
        assert_eq!(camera_label(Some(" "), None), None);
    }

    #[test]
    fn gps_conversion() {
        let lat = dms_to_decimal([33.0, 59.0, 24.0], "N");
        let lon = dms_to_decimal([118.0, 28.0, 12.0], "W");
        assert!((lat - 33.99).abs() < 1e-9);
        assert!((lon + 118.47).abs() < 1e-9);
        assert!(valid_coordinates(lat, lon));
        assert!(!valid_coordinates(0.0, 0.0));
        assert!(!valid_coordinates(91.0, 0.0));
    }

    #[test]
    fn non_image_files_have_no_exif() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.jpg");
        std::fs::write(&path, b"plain text").unwrap();
        assert_eq!(read_exif(&path), None);
    }
}
