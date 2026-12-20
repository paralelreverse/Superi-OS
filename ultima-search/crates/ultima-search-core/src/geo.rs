//! Offline embedded GeoNames city table with multilingual aliases, optional external
//! GeoNames TSV loader (`cities15000.txt`), and hemisphere-aware seasonal calculation
//! (Northern vs Southern flip).

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct GeoCity {
    pub canonical_name: &'static str,
    pub country: &'static str,
    pub lat: f64,
    pub lon: f64,
    pub aliases: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnedGeoCity {
    pub canonical_name: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
    pub aliases: Vec<String>,
}

pub const EMBEDDED_GEONAMES: &[GeoCity] = &[
    GeoCity { canonical_name: "Vienna", country: "Austria", lat: 48.2082, lon: 16.3738, aliases: &["vienna", "wien", "vieden", "viedeň", "vídeň"] },
    GeoCity { canonical_name: "Prague", country: "Czechia", lat: 50.0755, lon: 14.4378, aliases: &["prague", "praha", "prag"] },
    GeoCity { canonical_name: "Bratislava", country: "Slovakia", lat: 48.1486, lon: 17.1077, aliases: &["bratislava", "pressburg", "pozsony"] },
    GeoCity { canonical_name: "Budapest", country: "Hungary", lat: 47.4979, lon: 19.0402, aliases: &["budapest", "budapešť"] },
    GeoCity { canonical_name: "Warsaw", country: "Poland", lat: 52.2297, lon: 21.0122, aliases: &["warsaw", "warszawa", "varšava"] },
    GeoCity { canonical_name: "Krakow", country: "Poland", lat: 50.0647, lon: 19.9450, aliases: &["krakow", "kraków", "krakau", "krakov"] },
    GeoCity { canonical_name: "Munich", country: "Germany", lat: 48.1351, lon: 11.5820, aliases: &["munich", "münchen", "munchen", "mnichov"] },
    GeoCity { canonical_name: "Berlin", country: "Germany", lat: 52.5200, lon: 13.4050, aliases: &["berlin", "berlín"] },
    GeoCity { canonical_name: "Hamburg", country: "Germany", lat: 53.5511, lon: 9.9937, aliases: &["hamburg"] },
    GeoCity { canonical_name: "Zurich", country: "Switzerland", lat: 47.3769, lon: 8.5417, aliases: &["zurich", "zürich", "curych"] },
    GeoCity { canonical_name: "Geneva", country: "Switzerland", lat: 46.2044, lon: 6.1432, aliases: &["geneva", "genève", "genf"] },
    GeoCity { canonical_name: "Amsterdam", country: "Netherlands", lat: 52.3676, lon: 4.9041, aliases: &["amsterdam"] },
    GeoCity { canonical_name: "Brussels", country: "Belgium", lat: 50.8503, lon: 4.3517, aliases: &["brussels", "bruxelles", "brussel", "brusel"] },
    GeoCity { canonical_name: "Paris", country: "France", lat: 48.8566, lon: 2.3522, aliases: &["paris", "paříž", "paríž"] },
    GeoCity { canonical_name: "London", country: "United Kingdom", lat: 51.5074, lon: -0.1278, aliases: &["london", "londýn"] },
    GeoCity { canonical_name: "Dublin", country: "Ireland", lat: 53.3498, lon: -6.2603, aliases: &["dublin"] },
    GeoCity { canonical_name: "Rome", country: "Italy", lat: 41.9028, lon: 12.4964, aliases: &["rome", "roma", "řím", "rím"] },
    GeoCity { canonical_name: "Milan", country: "Italy", lat: 45.4642, lon: 9.1900, aliases: &["milan", "milano", "milán"] },
    GeoCity { canonical_name: "Venice", country: "Italy", lat: 45.4408, lon: 12.3155, aliases: &["venice", "venezia", "benátky"] },
    GeoCity { canonical_name: "Madrid", country: "Spain", lat: 40.4168, lon: -3.7038, aliases: &["madrid"] },
    GeoCity { canonical_name: "Barcelona", country: "Spain", lat: 41.3874, lon: 2.1686, aliases: &["barcelona"] },
    GeoCity { canonical_name: "Lisbon", country: "Portugal", lat: 38.7223, lon: -9.1393, aliases: &["lisbon", "lisboa", "lisabon"] },
    GeoCity { canonical_name: "Stockholm", country: "Sweden", lat: 59.3293, lon: 18.0686, aliases: &["stockholm"] },
    GeoCity { canonical_name: "Oslo", country: "Norway", lat: 59.9139, lon: 10.7522, aliases: &["oslo"] },
    GeoCity { canonical_name: "Copenhagen", country: "Denmark", lat: 55.6761, lon: 12.5683, aliases: &["copenhagen", "københavn", "kobenhavn", "kodaň"] },
    GeoCity { canonical_name: "Helsinki", country: "Finland", lat: 60.1699, lon: 24.9384, aliases: &["helsinki"] },
    GeoCity { canonical_name: "Athens", country: "Greece", lat: 37.9838, lon: 23.7275, aliases: &["athens", "athina", "atény"] },
    GeoCity { canonical_name: "Istanbul", country: "Turkey", lat: 41.0082, lon: 28.9784, aliases: &["istanbul"] },
    GeoCity { canonical_name: "Venice Beach, CA", country: "United States", lat: 33.9850, lon: -118.4695, aliases: &["venice beach", "los angeles", "santa monica"] },
    GeoCity { canonical_name: "San Francisco", country: "United States", lat: 37.7749, lon: -122.4194, aliases: &["san francisco", "sf"] },
    GeoCity { canonical_name: "Seattle", country: "United States", lat: 47.6062, lon: -122.3321, aliases: &["seattle"] },
    GeoCity { canonical_name: "Austin", country: "United States", lat: 30.2672, lon: -97.7431, aliases: &["austin"] },
    GeoCity { canonical_name: "Chicago", country: "United States", lat: 41.8781, lon: -87.6298, aliases: &["chicago"] },
    GeoCity { canonical_name: "New York", country: "United States", lat: 40.7128, lon: -74.0060, aliases: &["new york", "nyc"] },
    GeoCity { canonical_name: "Toronto", country: "Canada", lat: 43.6532, lon: -79.3832, aliases: &["toronto"] },
    GeoCity { canonical_name: "Sydney", country: "Australia", lat: -33.8688, lon: 151.2093, aliases: &["sydney"] },
    GeoCity { canonical_name: "Melbourne", country: "Australia", lat: -37.8136, lon: 144.9631, aliases: &["melbourne"] },
    GeoCity { canonical_name: "Tokyo", country: "Japan", lat: 35.6762, lon: 139.6503, aliases: &["tokyo", "tokio"] },
    GeoCity { canonical_name: "Seoul", country: "South Korea", lat: 37.5665, lon: 126.9780, aliases: &["seoul"] },
    GeoCity { canonical_name: "Singapore", country: "Singapore", lat: 1.3521, lon: 103.8198, aliases: &["singapore"] },
];

/// Compute astronomical/meteorological season from calendar month (`1..=12`)
/// and GPS latitude (flips seasons in the Southern Hemisphere).
pub fn compute_season(month: u32, latitude: Option<f64>) -> &'static str {
    let southern = latitude.map_or(false, |lat| lat < 0.0);
    let north_season = match month {
        3..=5 => "spring",
        6..=8 => "summer",
        9..=11 => "autumn",
        _ => "winter",
    };
    if !southern {
        return north_season;
    }
    match north_season {
        "spring" => "autumn",
        "summer" => "winter",
        "autumn" => "spring",
        _ => "summer",
    }
}

/// Offline reverse geocode via Haversine distance against embedded GeoNames entries
/// within `max_km` (default 60 km).
pub fn reverse_geocode_offline(lat: f64, lon: f64, max_km: f64) -> Option<(&'static str, &'static str)> {
    let mut best: Option<(f64, &GeoCity)> = None;
    for city in EMBEDDED_GEONAMES {
        let d = haversine_km(lat, lon, city.lat, city.lon);
        if d <= max_km && best.map_or(true, |(bd, _)| d < bd) {
            best = Some((d, city));
        }
    }
    best.map(|(_, c)| (c.canonical_name, c.country))
}

/// Reverse geocode checking both the embedded table and any optional loaded GeoNames TSV rows.
pub fn reverse_geocode_with_extra(
    lat: f64,
    lon: f64,
    max_km: f64,
    extra: &[OwnedGeoCity],
) -> Option<(String, String)> {
    let mut best: Option<(f64, String, String)> = None;
    for city in EMBEDDED_GEONAMES {
        let d = haversine_km(lat, lon, city.lat, city.lon);
        if d <= max_km && best.as_ref().map_or(true, |(bd, _, _)| d < *bd) {
            best = Some((d, city.canonical_name.to_string(), city.country.to_string()));
        }
    }
    for city in extra {
        let d = haversine_km(lat, lon, city.lat, city.lon);
        if d <= max_km && best.as_ref().map_or(true, |(bd, _, _)| d < *bd) {
            best = Some((d, city.canonical_name.clone(), city.country.clone()));
        }
    }
    best.map(|(_, n, c)| (n, c))
}

/// Resolve a multilingual city alias (e.g. `Wien` or `Viedeň`) to its canonical GeoNames city.
pub fn resolve_city_alias(token: &str) -> Option<&'static str> {
    let lower = token.trim().to_lowercase();
    for city in EMBEDDED_GEONAMES {
        if city.aliases.iter().any(|a| *a == lower) {
            return Some(city.canonical_name);
        }
    }
    None
}

/// Resolve a multilingual city alias against both embedded GeoNames and optional TSV rows.
pub fn resolve_city_alias_with_extra(token: &str, extra: &[OwnedGeoCity]) -> Option<String> {
    if let Some(hit) = resolve_city_alias(token) {
        return Some(hit.to_string());
    }
    let lower = token.trim().to_lowercase();
    for city in extra {
        if city.canonical_name.to_lowercase() == lower
            || city.aliases.iter().any(|a| a == &lower)
        {
            return Some(city.canonical_name.clone());
        }
    }
    None
}

/// Parse GeoNames TSV rows (supports standard 19-column `cities15000.txt` or compact
/// `name\tcountry\tlat\tlon\taliases_csv` format).
pub fn parse_geonames_tsv(tsv: &str) -> Vec<OwnedGeoCity> {
    let mut out = Vec::new();
    for line in tsv.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 9 {
            // Standard GeoNames dump: 1=name, 2=asciiname, 3=alternatenames, 4=lat, 5=lon, 8=country_code
            let name = cols[1].trim();
            let ascii = cols[2].trim();
            let Ok(lat) = cols[4].trim().parse::<f64>() else { continue };
            let Ok(lon) = cols[5].trim().parse::<f64>() else { continue };
            let country = cols[8].trim();
            if name.is_empty() {
                continue;
            }
            let mut aliases = vec![name.to_lowercase()];
            if !ascii.is_empty() && ascii.to_lowercase() != name.to_lowercase() {
                aliases.push(ascii.to_lowercase());
            }
            for a in cols[3].split(',').map(str::trim).filter(|s| !s.is_empty()).take(12) {
                let low = a.to_lowercase();
                if !aliases.contains(&low) {
                    aliases.push(low);
                }
            }
            out.push(OwnedGeoCity {
                canonical_name: name.to_string(),
                country: country.to_string(),
                lat,
                lon,
                aliases,
            });
        } else if cols.len() >= 4 {
            // Compact Ultima format: name \t country \t lat \t lon [\t alias1,alias2]
            let name = cols[0].trim();
            let country = cols[1].trim();
            let Ok(lat) = cols[2].trim().parse::<f64>() else { continue };
            let Ok(lon) = cols[3].trim().parse::<f64>() else { continue };
            if name.is_empty() {
                continue;
            }
            let mut aliases = vec![name.to_lowercase()];
            if let Some(extra_aliases) = cols.get(4) {
                for a in extra_aliases.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let low = a.to_lowercase();
                    if !aliases.contains(&low) {
                        aliases.push(low);
                    }
                }
            }
            out.push(OwnedGeoCity {
                canonical_name: name.to_string(),
                country: country.to_string(),
                lat,
                lon,
                aliases,
            });
        }
    }
    out
}

/// Load optional extra GeoNames TSV cities from disk (returns empty if file does not exist).
pub fn load_extra_geonames_tsv(path: &Path) -> Vec<OwnedGeoCity> {
    fs::read_to_string(path)
        .ok()
        .map(|s| parse_geonames_tsv(&s))
        .unwrap_or_default()
}

fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    const R: f64 = 6371.0;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    2.0 * R * a.sqrt().asin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_multilingual_city_aliases_and_hemisphere_seasons() {
        assert_eq!(resolve_city_alias("Wien"), Some("Vienna"));
        assert_eq!(resolve_city_alias("Viedeň"), Some("Vienna"));
        assert_eq!(resolve_city_alias("Praha"), Some("Prague"));
        assert_eq!(resolve_city_alias("Kraków"), Some("Krakow"));
        assert_eq!(resolve_city_alias("København"), Some("Copenhagen"));
        assert_eq!(resolve_city_alias("Paříž"), Some("Paris"));
        assert_eq!(compute_season(7, Some(48.2)), "summer");
        assert_eq!(compute_season(7, Some(-33.8)), "winter");
        let (city, country) = reverse_geocode_offline(50.08, 14.43, 50.0).unwrap();
        assert_eq!(city, "Prague");
        assert_eq!(country, "Czechia");
    }

    #[test]
    fn parses_geonames_tsv_and_merges_extra_cities() {
        let tsv = "# comment\n\
                   3057600\tKošice\tKosice\tKassa,Kaschau\t48.7164\t21.2611\tP\tPPLA\tSK\n\
                   Brno\tCzechia\t49.1951\t16.6068\tbrünn,brunn\n";
        let extra = parse_geonames_tsv(tsv);
        assert_eq!(extra.len(), 2);
        assert_eq!(
            resolve_city_alias_with_extra("Kassa", &extra).as_deref(),
            Some("Košice")
        );
        assert_eq!(
            resolve_city_alias_with_extra("Brünn", &extra).as_deref(),
            Some("Brno")
        );
        let (city, country) = reverse_geocode_with_extra(49.20, 16.61, 30.0, &extra).unwrap();
        assert_eq!(city, "Brno");
        assert_eq!(country, "Czechia");
    }
}
