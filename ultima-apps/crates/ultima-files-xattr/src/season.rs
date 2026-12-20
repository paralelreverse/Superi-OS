//! Hemisphere-aware meteorological season for a date.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    /// Meteorological season for `month` (1–12) in `hemisphere`.
    pub fn from_month(month: u32, hemisphere: Hemisphere) -> Option<Self> {
        let north = match month {
            3..=5 => Self::Spring,
            6..=8 => Self::Summer,
            9..=11 => Self::Autumn,
            12 | 1 | 2 => Self::Winter,
            _ => return None,
        };
        Some(match hemisphere {
            Hemisphere::North => north,
            Hemisphere::South => north.opposite(),
        })
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Spring => Self::Autumn,
            Self::Summer => Self::Winter,
            Self::Autumn => Self::Spring,
            Self::Winter => Self::Summer,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spring => "spring",
            Self::Summer => "summer",
            Self::Autumn => "autumn",
            Self::Winter => "winter",
        }
    }

    /// Parse a stored `user.ultima.season` value (`fall` accepted for autumn).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "spring" => Some(Self::Spring),
            "summer" => Some(Self::Summer),
            "autumn" | "fall" => Some(Self::Autumn),
            "winter" => Some(Self::Winter),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Hemisphere {
    #[default]
    North,
    South,
}

impl Hemisphere {
    pub fn from_latitude(lat: f64) -> Self {
        if lat < 0.0 {
            Self::South
        } else {
            Self::North
        }
    }

    /// Best guess from an IANA time zone name such as `Australia/Sydney`.
    /// Unknown or northern zones give [`Hemisphere::North`].
    pub fn from_timezone(tz: &str) -> Self {
        const SOUTH_PREFIXES: &[&str] = &[
            "Australia/",
            "Antarctica/",
            "America/Argentina/",
            "Brazil/",
            "Chile/",
        ];
        const SOUTH_ZONES: &[&str] = &[
            "NZ",
            "NZ-CHAT",
            "Pacific/Auckland",
            "Pacific/Chatham",
            "Pacific/Fiji",
            "Pacific/Tongatapu",
            "Pacific/Apia",
            "Pacific/Noumea",
            "Pacific/Efate",
            "Pacific/Port_Moresby",
            "Pacific/Norfolk",
            "Pacific/Rarotonga",
            "Pacific/Tahiti",
            "Pacific/Easter",
            "America/Sao_Paulo",
            "America/Santiago",
            "America/Punta_Arenas",
            "America/Montevideo",
            "America/Asuncion",
            "America/Lima",
            "America/La_Paz",
            "America/Campo_Grande",
            "America/Cuiaba",
            "America/Bahia",
            "America/Maceio",
            "America/Recife",
            "America/Fortaleza",
            "America/Araguaina",
            "America/Porto_Velho",
            "America/Rio_Branco",
            "America/Manaus",
            "America/Noronha",
            "Atlantic/Stanley",
            "Atlantic/South_Georgia",
            "Atlantic/St_Helena",
            "Africa/Johannesburg",
            "Africa/Maputo",
            "Africa/Harare",
            "Africa/Lusaka",
            "Africa/Windhoek",
            "Africa/Gaborone",
            "Africa/Maseru",
            "Africa/Mbabane",
            "Africa/Blantyre",
            "Africa/Lubumbashi",
            "Africa/Luanda",
            "Africa/Dar_es_Salaam",
            "Africa/Kinshasa",
            "Africa/Brazzaville",
            "Africa/Bujumbura",
            "Africa/Kigali",
            "Indian/Antananarivo",
            "Indian/Mauritius",
            "Indian/Reunion",
            "Indian/Mayotte",
            "Indian/Comoro",
            "Indian/Kerguelen",
            "Indian/Cocos",
            "Indian/Christmas",
            "Asia/Jakarta",
            "Asia/Makassar",
            "Asia/Jayapura",
            "Asia/Dili",
        ];
        let tz = tz.trim();
        if SOUTH_PREFIXES.iter().any(|p| tz.starts_with(p)) || SOUTH_ZONES.contains(&tz) {
            Self::South
        } else {
            Self::North
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn northern_and_southern_seasons() {
        assert_eq!(Season::from_month(7, Hemisphere::North), Some(Season::Summer));
        assert_eq!(Season::from_month(7, Hemisphere::South), Some(Season::Winter));
        assert_eq!(Season::from_month(12, Hemisphere::North), Some(Season::Winter));
        assert_eq!(Season::from_month(4, Hemisphere::South), Some(Season::Autumn));
        assert_eq!(Season::from_month(13, Hemisphere::North), None);
    }

    #[test]
    fn hemisphere_guesses() {
        assert_eq!(Hemisphere::from_timezone("Australia/Sydney"), Hemisphere::South);
        assert_eq!(Hemisphere::from_timezone("America/Argentina/Cordoba"), Hemisphere::South);
        assert_eq!(Hemisphere::from_timezone("Europe/Istanbul"), Hemisphere::North);
        assert_eq!(Hemisphere::from_timezone(""), Hemisphere::North);
        assert_eq!(Hemisphere::from_latitude(-1.0), Hemisphere::South);
    }

    #[test]
    fn parse_round_trips() {
        for s in [Season::Spring, Season::Summer, Season::Autumn, Season::Winter] {
            assert_eq!(Season::parse(s.as_str()), Some(s));
        }
        assert_eq!(Season::parse("Fall"), Some(Season::Autumn));
    }
}
