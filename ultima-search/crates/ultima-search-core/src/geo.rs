//! Offline embedded GeoNames city table with multilingual aliases and
//! hemisphere-aware seasonal calculation (Northern vs Southern flip).

#[derive(Debug, Clone, Copy)]
pub struct GeoCity {
    pub canonical_name: &'static str,
    pub country: &'static str,
    pub lat: f64,
    pub lon: f64,
    pub aliases: &'static [&'static str],
}

pub const EMBEDDED_GEONAMES: &[GeoCity] = &[
    GeoCity { canonical_name: "Vienna", country: "Austria", lat: 48.2082, lon: 16.3738, aliases: &["vienna", "wien", "vieden", "viedeň", "vídeň"] },
    GeoCity { canonical_name: "Prague", country: "Czechia", lat: 50.0755, lon: 14.4378, aliases: &["prague", "praha", "prag"] },
    GeoCity { canonical_name: "Munich", country: "Germany", lat: 48.1351, lon: 11.5820, aliases: &["munich", "münchen", "munchen", "mnichov"] },
    GeoCity { canonical_name: "Berlin", country: "Germany", lat: 52.5200, lon: 13.4050, aliases: &["berlin", "berlín"] },
    GeoCity { canonical_name: "Paris", country: "France", lat: 48.8566, lon: 2.3522, aliases: &["paris", "paříž"] },
    GeoCity { canonical_name: "London", country: "United Kingdom", lat: 51.5074, lon: -0.1278, aliases: &["london", "londýn"] },
    GeoCity { canonical_name: "Venice Beach, CA", country: "United States", lat: 33.9850, lon: -118.4695, aliases: &["venice beach", "los angeles", "santa monica"] },
    GeoCity { canonical_name: "San Francisco", country: "United States", lat: 37.7749, lon: -122.4194, aliases: &["san francisco", "sf"] },
    GeoCity { canonical_name: "New York", country: "United States", lat: 40.7128, lon: -74.0060, aliases: &["new york", "nyc"] },
    GeoCity { canonical_name: "Sydney", country: "Australia", lat: -33.8688, lon: 151.2093, aliases: &["sydney"] },
    GeoCity { canonical_name: "Tokyo", country: "Japan", lat: 35.6762, lon: 139.6503, aliases: &["tokyo", "tokio"] },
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
        assert_eq!(compute_season(7, Some(48.2)), "summer");
        assert_eq!(compute_season(7, Some(-33.8)), "winter");
        let (city, country) = reverse_geocode_offline(50.08, 14.43, 50.0).unwrap();
        assert_eq!(city, "Prague");
        assert_eq!(country, "Czechia");
    }
}
