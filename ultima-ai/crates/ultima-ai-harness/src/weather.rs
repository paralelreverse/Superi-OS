//! Online `weather` tool backed by Open-Meteo (zero API key, zero GPS/IP geolocation).
//!
//! Only uses a city explicitly passed by the user or saved in `settings.json`
//! (`assistant_weather_city`). Offline by default; omitted from model tools when internet is off.

use crate::web_search::{fetch_validated_bytes, FetchPolicy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherReport {
    pub location: String,
    pub latitude: f64,
    pub longitude: f64,
    pub current_temp_c: f64,
    pub apparent_temp_c: f64,
    pub humidity_percent: f64,
    pub wind_kph: f64,
    pub condition: String,
    pub daily: Vec<DailyForecast>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyForecast {
    pub date: String,
    pub condition: String,
    pub max_c: f64,
    pub min_c: f64,
    pub precip_prob_percent: u64,
}

pub fn wmo_weather_description(code: u64) -> &'static str {
    match code {
        0 => "Clear sky",
        1 => "Mainly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 | 63 | 65 => "Rain",
        66 | 67 => "Freezing rain",
        71 | 73 | 75 | 77 => "Snow",
        80..=82 => "Rain showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm with hail",
        _ => "Unknown conditions",
    }
}

pub fn read_default_weather_city(settings_path: &Path) -> Option<String> {
    fs::read_to_string(settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("assistant_weather_city")?.as_str().map(str::to_string))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn encode_city(city: &str) -> String {
    let mut out = String::with_capacity(city.len());
    for b in city.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub fn parse_geocoding_response(json: &Value) -> Result<(String, f64, f64), String> {
    let first = json
        .get("results")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .ok_or_else(|| "City not found in Open-Meteo geocoding".to_string())?;
    let name = first.get("name").and_then(Value::as_str).unwrap_or("Unknown");
    let country = first.get("country").and_then(Value::as_str).unwrap_or("");
    let lat = first
        .get("latitude")
        .and_then(Value::as_f64)
        .ok_or_else(|| "Geocoding response missing latitude".to_string())?;
    let lon = first
        .get("longitude")
        .and_then(Value::as_f64)
        .ok_or_else(|| "Geocoding response missing longitude".to_string())?;
    let label = if country.is_empty() {
        name.to_string()
    } else {
        format!("{name}, {country}")
    };
    Ok((label, lat, lon))
}

pub fn parse_forecast_response(
    location: String,
    latitude: f64,
    longitude: f64,
    json: &Value,
) -> Result<WeatherReport, String> {
    let current = json
        .get("current")
        .ok_or_else(|| "Open-Meteo response missing `current` weather".to_string())?;
    let current_temp_c = current.get("temperature_2m").and_then(Value::as_f64).unwrap_or(0.0);
    let apparent_temp_c = current
        .get("apparent_temperature")
        .and_then(Value::as_f64)
        .unwrap_or(current_temp_c);
    let humidity_percent = current
        .get("relative_humidity_2m")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let wind_kph = current.get("wind_speed_10m").and_then(Value::as_f64).unwrap_or(0.0);
    let code = current.get("weather_code").and_then(Value::as_u64).unwrap_or(0);

    let mut daily = Vec::new();
    if let Some(d) = json.get("daily") {
        let times = d.get("time").and_then(Value::as_array);
        let codes = d.get("weather_code").and_then(Value::as_array);
        let maxs = d.get("temperature_2m_max").and_then(Value::as_array);
        let mins = d.get("temperature_2m_min").and_then(Value::as_array);
        let precips = d
            .get("precipitation_probability_max")
            .and_then(Value::as_array);
        if let Some(times) = times {
            for i in 0..times.len() {
                daily.push(DailyForecast {
                    date: times[i].as_str().unwrap_or("").to_string(),
                    condition: wmo_weather_description(
                        codes.and_then(|a| a.get(i)).and_then(Value::as_u64).unwrap_or(0),
                    )
                    .to_string(),
                    max_c: maxs.and_then(|a| a.get(i)).and_then(Value::as_f64).unwrap_or(0.0),
                    min_c: mins.and_then(|a| a.get(i)).and_then(Value::as_f64).unwrap_or(0.0),
                    precip_prob_percent: precips
                        .and_then(|a| a.get(i))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                });
            }
        }
    }

    Ok(WeatherReport {
        location,
        latitude,
        longitude,
        current_temp_c,
        apparent_temp_c,
        humidity_percent,
        wind_kph,
        condition: wmo_weather_description(code).to_string(),
        daily,
    })
}

/// Fetch weather from Open-Meteo using either `city_arg` or Settings `assistant_weather_city`.
/// Never uses GPS or IP geolocation.
pub async fn execute_weather(
    city_arg: Option<&str>,
    days: u32,
    settings_path: &Path,
) -> Result<(String, String), String> {
    let city = city_arg
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| read_default_weather_city(settings_path))
        .ok_or_else(|| {
            "No city provided and no default city set in Settings → Local AI & Search (ProtOS never guesses your location from IP or GPS).".to_string()
        })?;

    let days = days.clamp(1, 7);
    let pol = FetchPolicy::production_api();
    let geo_url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
        encode_city(&city)
    );
    let geo_doc = fetch_validated_bytes(&geo_url, &[], &pol).await?;
    let geo_json: Value = serde_json::from_slice(&geo_doc.bytes)
        .map_err(|e| format!("Invalid Open-Meteo geocoding JSON: {e}"))?;
    let (location, lat, lon) = parse_geocoding_response(&geo_json)?;

    let fc_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days={days}"
    );
    let fc_doc = fetch_validated_bytes(&fc_url, &[], &pol).await?;
    let fc_json: Value = serde_json::from_slice(&fc_doc.bytes)
        .map_err(|e| format!("Invalid Open-Meteo forecast JSON: {e}"))?;
    let report = parse_forecast_response(location.clone(), lat, lon, &fc_json)?;

    let trace = format!("Open-Meteo weather for \"{location}\" ({fc_url})");
    let obs = json!({ "ok": true, "weather": report }).to_string();
    Ok((trace, obs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_meteo_geocoding_and_forecast_payloads() {
        let geo = json!({
            "results": [{
                "name": "Prague",
                "country": "Czechia",
                "latitude": 50.08804,
                "longitude": 14.42076
            }]
        });
        let (loc, lat, lon) = parse_geocoding_response(&geo).unwrap();
        assert_eq!(loc, "Prague, Czechia");
        assert!((lat - 50.08804).abs() < 1e-4);

        let fc = json!({
            "current": {
                "temperature_2m": 4.5,
                "apparent_temperature": 1.2,
                "relative_humidity_2m": 78.0,
                "wind_speed_10m": 14.0,
                "weather_code": 2
            },
            "daily": {
                "time": ["2026-12-20", "2026-12-21"],
                "weather_code": [2, 71],
                "temperature_2m_max": [6.0, 2.0],
                "temperature_2m_min": [1.0, -3.0],
                "precipitation_probability_max": [15, 70]
            }
        });
        let rep = parse_forecast_response(loc, lat, lon, &fc).unwrap();
        assert_eq!(rep.condition, "Partly cloudy");
        assert_eq!(rep.daily.len(), 2);
        assert_eq!(rep.daily[1].condition, "Snow");
        assert_eq!(rep.daily[1].precip_prob_percent, 70);
    }

    #[tokio::test]
    async fn refuses_weather_without_city_or_setting_never_geolocating() {
        let missing_cfg = std::env::temp_dir().join("ultima_no_weather_city_cfg.json");
        let _ = fs::remove_file(&missing_cfg);
        let err = execute_weather(None, 3, &missing_cfg).await.unwrap_err();
        assert!(err.contains("never guesses your location"));
    }
}
