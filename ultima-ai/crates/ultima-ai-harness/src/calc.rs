//! Deterministic `calculator` and `unit_convert` (local) + `currency_convert` (online ECB).
//!
//! Small 2B models make frequent arithmetic errors, so `calculator` provides an exact
//! pure-Rust recursive-descent evaluator and `unit_convert` handles physical units locally.
//! `currency_convert` is online-only (omitted from model tools when internet is off),
//! using European Central Bank daily reference rates cached for 24 hours.

use crate::web_search::{fetch_validated_bytes, FetchPolicy};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ECB_DAILY_RATES_URL: &str =
    "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
const ECB_CACHE_MAX_AGE_SECS: u64 = 24 * 60 * 60;

// ---------------------------------------------------------------------------
// Deterministic Arithmetic Parser (`calculator`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())) {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '_')
            {
                i += 1;
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let raw: String = chars[start..i].iter().filter(|&&ch| ch != '_').collect();
            let val: f64 = raw
                .parse()
                .map_err(|_| format!("Invalid number literal `{raw}`"))?;
            tokens.push(Token::Num(val));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            tokens.push(Token::Ident(ident.to_ascii_lowercase()));
            continue;
        }
        match c {
            '+' => tokens.push(Token::Plus),
            '-' | '−' => tokens.push(Token::Minus),
            '*' | '×' => {
                if chars.get(i + 1) == Some(&'*') {
                    tokens.push(Token::Caret);
                    i += 1;
                } else {
                    tokens.push(Token::Star);
                }
            }
            '/' | '÷' => tokens.push(Token::Slash),
            '%' => tokens.push(Token::Percent),
            '^' => tokens.push(Token::Caret),
            '(' => tokens.push(Token::LParen),
            ')' => tokens.push(Token::RParen),
            ',' => tokens.push(Token::Comma),
            other => return Err(format!("Unexpected character `{other}` in expression")),
        }
        i += 1;
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_expr(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_term()?;
        while let Some(tok) = self.peek() {
            match tok {
                Token::Plus => {
                    self.next();
                    lhs += self.parse_term()?;
                }
                Token::Minus => {
                    self.next();
                    lhs -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_power()?;
        while let Some(tok) = self.peek() {
            match tok {
                Token::Star => {
                    self.next();
                    lhs *= self.parse_power()?;
                }
                Token::Slash => {
                    self.next();
                    let rhs = self.parse_power()?;
                    if rhs == 0.0 {
                        return Err("Division by zero".into());
                    }
                    lhs /= rhs;
                }
                Token::Percent => {
                    self.next();
                    let rhs = self.parse_power()?;
                    if rhs == 0.0 {
                        return Err("Modulo by zero".into());
                    }
                    lhs %= rhs;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    // Right-associative power: 2^3^2 == 2^(3^2) == 512
    fn parse_power(&mut self) -> Result<f64, String> {
        let base = self.parse_unary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let exp = self.parse_power()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(Token::Plus) => {
                self.next();
                self.parse_unary()
            }
            Some(Token::Minus) => {
                self.next();
                Ok(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        match self.next() {
            Some(Token::Num(v)) => Ok(v),
            Some(Token::LParen) => {
                let val = self.parse_expr()?;
                match self.next() {
                    Some(Token::RParen) => Ok(val),
                    _ => Err("Expected closing `)`".into()),
                }
            }
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Token::RParen)) {
                        return Err(format!("Expected `)` after arguments to `{name}`"));
                    }
                    eval_function(&name, &args)
                } else {
                    match name.as_str() {
                        "pi" => Ok(std::f64::consts::PI),
                        "e" => Ok(std::f64::consts::E),
                        "tau" => Ok(std::f64::consts::TAU),
                        other => Err(format!("Unknown constant `{other}`")),
                    }
                }
            }
            Some(tok) => Err(format!("Unexpected token `{tok:?}`")),
            None => Err("Unexpected end of expression".into()),
        }
    }
}

fn eval_function(name: &str, args: &[f64]) -> Result<f64, String> {
    let unary = |f: fn(f64) -> f64| -> Result<f64, String> {
        if args.len() != 1 {
            return Err(format!("`{name}` expects 1 argument, got {}", args.len()));
        }
        Ok(f(args[0]))
    };
    match name {
        "sqrt" => {
            if args.len() != 1 || args[0] < 0.0 {
                return Err("`sqrt` expects one non-negative argument".into());
            }
            Ok(args[0].sqrt())
        }
        "abs" => unary(f64::abs),
        "round" => unary(f64::round),
        "floor" => unary(f64::floor),
        "ceil" => unary(f64::ceil),
        "sin" => unary(f64::sin),
        "cos" => unary(f64::cos),
        "tan" => unary(f64::tan),
        "asin" => unary(f64::asin),
        "acos" => unary(f64::acos),
        "atan" => unary(f64::atan),
        "ln" => unary(f64::ln),
        "log" | "log10" => unary(f64::log10),
        "log2" => unary(f64::log2),
        "exp" => unary(f64::exp),
        "pow" => {
            if args.len() != 2 {
                return Err("`pow` expects 2 arguments".into());
            }
            Ok(args[0].powf(args[1]))
        }
        "min" => {
            if args.is_empty() {
                return Err("`min` expects at least 1 argument".into());
            }
            Ok(args.iter().copied().fold(f64::INFINITY, f64::min))
        }
        "max" => {
            if args.is_empty() {
                return Err("`max` expects at least 1 argument".into());
            }
            Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        }
        other => Err(format!("Unknown math function `{other}`")),
    }
}

/// Evaluate a mathematical expression deterministically.
pub fn evaluate_expression(expr: &str) -> Result<f64, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err("Expression cannot be empty".into());
    }
    let tokens = tokenize(trimmed)?;
    let mut parser = Parser { tokens, pos: 0 };
    let val = parser.parse_expr()?;
    if parser.pos < parser.tokens.len() {
        return Err("Unexpected trailing tokens in expression".into());
    }
    if !val.is_finite() {
        return Err("Result is not a finite number".into());
    }
    Ok(val)
}

pub fn format_clean_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-11 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

// ---------------------------------------------------------------------------
// Deterministic Physical Unit Conversion (`unit_convert`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dimension {
    Length,
    Mass,
    Temperature,
    Volume,
    Area,
    Speed,
    Time,
    Data,
    Pressure,
    Energy,
    Power,
    Angle,
}

fn lookup_linear_unit(raw: &str) -> Option<(Dimension, f64, &'static str)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        // Length (base: meter)
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Some((Dimension::Length, 1e-3, "mm")),
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Some((Dimension::Length, 1e-2, "cm")),
        "m" | "meter" | "meters" | "metre" | "metres" => Some((Dimension::Length, 1.0, "m")),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Some((Dimension::Length, 1e3, "km")),
        "in" | "inch" | "inches" => Some((Dimension::Length, 0.0254, "in")),
        "ft" | "foot" | "feet" => Some((Dimension::Length, 0.3048, "ft")),
        "yd" | "yard" | "yards" => Some((Dimension::Length, 0.9144, "yd")),
        "mi" | "mile" | "miles" => Some((Dimension::Length, 1609.344, "mi")),
        "nmi" | "nm" => Some((Dimension::Length, 1852.0, "nmi")),
        // Mass (base: kilogram)
        "mg" | "milligram" | "milligrams" => Some((Dimension::Mass, 1e-6, "mg")),
        "g" | "gram" | "grams" => Some((Dimension::Mass, 1e-3, "g")),
        "kg" | "kilogram" | "kilograms" => Some((Dimension::Mass, 1.0, "kg")),
        "t" | "tonne" | "tonnes" => Some((Dimension::Mass, 1000.0, "t")),
        "oz" | "ounce" | "ounces" => Some((Dimension::Mass, 0.028_349_523_125, "oz")),
        "lb" | "lbs" | "pound" | "pounds" => Some((Dimension::Mass, 0.453_592_37, "lb")),
        "st" | "stone" => Some((Dimension::Mass, 6.350_293_18, "st")),
        // Volume (base: liter)
        "ml" | "milliliter" | "milliliters" | "millilitre" => Some((Dimension::Volume, 1e-3, "ml")),
        "cl" => Some((Dimension::Volume, 1e-2, "cl")),
        "dl" => Some((Dimension::Volume, 1e-1, "dl")),
        "l" | "liter" | "liters" | "litre" | "litres" => Some((Dimension::Volume, 1.0, "L")),
        "m3" => Some((Dimension::Volume, 1000.0, "m³")),
        "tsp" | "teaspoon" => Some((Dimension::Volume, 0.004_928_921_593_75, "tsp")),
        "tbsp" | "tablespoon" => Some((Dimension::Volume, 0.014_786_764_781_25, "tbsp")),
        "floz" | "fl_oz" => Some((Dimension::Volume, 0.029_573_529_562_5, "fl oz")),
        "cup" | "cups" => Some((Dimension::Volume, 0.236_588_236_5, "cup")),
        "pt" | "pint" | "pints" => Some((Dimension::Volume, 0.473_176_473, "pt")),
        "qt" | "quart" | "quarts" => Some((Dimension::Volume, 0.946_352_946, "qt")),
        "gal" | "gallon" | "gallons" => Some((Dimension::Volume, 3.785_411_784, "gal")),
        // Area (base: m^2)
        "mm2" => Some((Dimension::Area, 1e-6, "mm²")),
        "cm2" => Some((Dimension::Area, 1e-4, "cm²")),
        "m2" | "sqm" => Some((Dimension::Area, 1.0, "m²")),
        "km2" => Some((Dimension::Area, 1e6, "km²")),
        "ha" | "hectare" | "hectares" => Some((Dimension::Area, 1e4, "ha")),
        "ft2" | "sqft" => Some((Dimension::Area, 0.092_903_04, "ft²")),
        "ac" | "acre" | "acres" => Some((Dimension::Area, 4046.856_422_4, "acre")),
        // Speed (base: m/s)
        "mps" | "m/s" => Some((Dimension::Speed, 1.0, "m/s")),
        "kph" | "km/h" | "kmh" => Some((Dimension::Speed, 1.0 / 3.6, "km/h")),
        "mph" => Some((Dimension::Speed, 0.447_04, "mph")),
        "kn" | "kt" | "knot" | "knots" => Some((Dimension::Speed, 1852.0 / 3600.0, "kn")),
        // Time (base: second)
        "ms" | "millisecond" | "milliseconds" => Some((Dimension::Time, 1e-3, "ms")),
        "s" | "sec" | "second" | "seconds" => Some((Dimension::Time, 1.0, "s")),
        "min" | "minute" | "minutes" => Some((Dimension::Time, 60.0, "min")),
        "h" | "hr" | "hour" | "hours" => Some((Dimension::Time, 3600.0, "h")),
        "d" | "day" | "days" => Some((Dimension::Time, 86400.0, "d")),
        "wk" | "week" | "weeks" => Some((Dimension::Time, 604800.0, "wk")),
        // Digital Storage (base: byte)
        "b" | "byte" | "bytes" => Some((Dimension::Data, 1.0, "B")),
        "kb" => Some((Dimension::Data, 1e3, "KB")),
        "mb" => Some((Dimension::Data, 1e6, "MB")),
        "gb" => Some((Dimension::Data, 1e9, "GB")),
        "tb" => Some((Dimension::Data, 1e12, "TB")),
        "kib" => Some((Dimension::Data, 1024.0, "KiB")),
        "mib" => Some((Dimension::Data, 1024.0 * 1024.0, "MiB")),
        "gib" => Some((Dimension::Data, 1024.0 * 1024.0 * 1024.0, "GiB")),
        "tib" => Some((Dimension::Data, 1024.0_f64.powi(4), "TiB")),
        // Pressure (base: Pa)
        "pa" => Some((Dimension::Pressure, 1.0, "Pa")),
        "kpa" => Some((Dimension::Pressure, 1e3, "kPa")),
        "bar" => Some((Dimension::Pressure, 1e5, "bar")),
        "psi" => Some((Dimension::Pressure, 6894.757_293_168, "psi")),
        "atm" => Some((Dimension::Pressure, 101_325.0, "atm")),
        // Energy (base: J)
        "j" | "joule" | "joules" => Some((Dimension::Energy, 1.0, "J")),
        "kj" => Some((Dimension::Energy, 1e3, "kJ")),
        "cal" => Some((Dimension::Energy, 4.184, "cal")),
        "kcal" => Some((Dimension::Energy, 4184.0, "kcal")),
        "wh" => Some((Dimension::Energy, 3600.0, "Wh")),
        "kwh" => Some((Dimension::Energy, 3_600_000.0, "kWh")),
        // Power (base: W)
        "w" | "watt" | "watts" => Some((Dimension::Power, 1.0, "W")),
        "kw" => Some((Dimension::Power, 1e3, "kW")),
        "hp" => Some((Dimension::Power, 745.699_871_582_270_2, "hp")),
        // Angle (base: rad)
        "rad" | "radian" | "radians" => Some((Dimension::Angle, 1.0, "rad")),
        "deg" | "degree" | "degrees" => Some((Dimension::Angle, std::f64::consts::PI / 180.0, "deg")),
        _ => None,
    }
}

fn is_temp_unit(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "c" | "°c" | "celsius" => Some("°C"),
        "f" | "°f" | "fahrenheit" => Some("°F"),
        "k" | "kelvin" => Some("K"),
        _ => None,
    }
}

fn looks_like_currency(raw: &str) -> bool {
    const CODES: &[&str] = &[
        "EUR", "USD", "GBP", "JPY", "CHF", "CAD", "AUD", "CZK", "PLN", "SEK", "NOK", "DKK",
        "HUF", "RON", "BGN", "ISK", "TRY", "CNY", "HKD", "SGD", "KRW", "INR", "BRL", "MXN",
        "ZAR", "NZD", "ILS", "PHP", "MYR", "IDR", "THB",
    ];
    CODES.contains(&raw.trim().to_ascii_uppercase().as_str())
}

/// Convert physical units deterministically offline.
pub fn convert_physical_units(
    value: f64,
    from: &str,
    to: &str,
) -> Result<(f64, &'static str), String> {
    if !value.is_finite() {
        return Err("Input value must be finite".into());
    }
    if looks_like_currency(from) && looks_like_currency(to) {
        return Err(
            "Currency conversion uses online ECB daily rates via `currency_convert` (requires 'Let Assistant use the internet' in Settings)."
                .into(),
        );
    }
    if let (Some(tf), Some(tt)) = (is_temp_unit(from), is_temp_unit(to)) {
        let celsius = match tf {
            "°C" => value,
            "°F" => (value - 32.0) * 5.0 / 9.0,
            "K" => value - 273.15,
            _ => unreachable!(),
        };
        let out = match tt {
            "°C" => celsius,
            "°F" => celsius * 9.0 / 5.0 + 32.0,
            "K" => celsius + 273.15,
            _ => unreachable!(),
        };
        return Ok((out, tt));
    }
    let (dim_from, f_from, _) = lookup_linear_unit(from)
        .ok_or_else(|| format!("Unsupported unit `{from}`"))?;
    let (dim_to, f_to, label_to) = lookup_linear_unit(to)
        .ok_or_else(|| format!("Unsupported unit `{to}`"))?;
    if dim_from != dim_to {
        return Err(format!(
            "Cannot convert `{from}` ({dim_from:?}) to `{to}` ({dim_to:?})"
        ));
    }
    let _ = Dimension::Temperature;
    Ok((value * f_from / f_to, label_to))
}

// ---------------------------------------------------------------------------
// Online Currency Conversion (`currency_convert` via ECB Daily Rates)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EcbRatesCache {
    pub fetched_at_unix: u64,
    pub date: String,
    pub rates_per_eur: HashMap<String, f64>,
}

pub fn default_ecb_cache_path() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::cache_dir)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/assistant/ecb-rates.json")
}

/// Parse European Central Bank `eurofxref-daily.xml` into `(date, rates_per_eur)`.
pub fn parse_ecb_daily_xml(xml: &str) -> Result<(String, HashMap<String, f64>), String> {
    let mut rates = HashMap::new();
    rates.insert("EUR".to_string(), 1.0);
    let mut date = String::new();

    for line in xml.lines() {
        let trimmed = line.trim();
        if date.is_empty() {
            if let Some(pos) = trimmed.find("time='").or_else(|| trimmed.find("time=\"")) {
                let quote = trimmed.as_bytes()[pos + 5] as char;
                let rest = &trimmed[pos + 6..];
                if let Some(end) = rest.find(quote) {
                    date = rest[..end].to_string();
                }
            }
        }
        if let Some(c_pos) = trimmed.find("currency='").or_else(|| trimmed.find("currency=\"")) {
            let quote = trimmed.as_bytes()[c_pos + 9] as char;
            let rest_c = &trimmed[c_pos + 10..];
            let Some(c_end) = rest_c.find(quote) else {
                continue;
            };
            let code = rest_c[..c_end].to_ascii_uppercase();
            if let Some(r_pos) = trimmed.find("rate='").or_else(|| trimmed.find("rate=\"")) {
                let r_quote = trimmed.as_bytes()[r_pos + 5] as char;
                let rest_r = &trimmed[r_pos + 6..];
                if let Some(r_end) = rest_r.find(r_quote) {
                    if let Ok(rate) = rest_r[..r_end].parse::<f64>() {
                        if rate > 0.0 && rate.is_finite() {
                            rates.insert(code, rate);
                        }
                    }
                }
            }
        }
    }

    if rates.len() <= 1 {
        return Err("Could not parse any currency rates from ECB XML".into());
    }
    Ok((date, rates))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn convert_with_rates(
    amount: f64,
    from: &str,
    to: &str,
    rates_per_eur: &HashMap<String, f64>,
) -> Result<f64, String> {
    let f = from.trim().to_ascii_uppercase();
    let t = to.trim().to_ascii_uppercase();
    let r_from = rates_per_eur
        .get(&f)
        .copied()
        .ok_or_else(|| format!("Unsupported ECB currency code `{f}`"))?;
    let r_to = rates_per_eur
        .get(&t)
        .copied()
        .ok_or_else(|| format!("Unsupported ECB currency code `{t}`"))?;
    Ok((amount / r_from) * r_to)
}

/// Convert currencies using ECB daily reference rates cached for 24 hours.
/// Returns `(converted_amount, rate_date, fetched_online_now)`.
pub async fn convert_currency_ecb(
    amount: f64,
    from: &str,
    to: &str,
    cache_path: &Path,
) -> Result<(f64, String, bool), String> {
    if !amount.is_finite() {
        return Err("Currency amount must be finite".into());
    }
    let now = now_unix_secs();
    if let Ok(raw) = fs::read_to_string(cache_path) {
        if let Ok(cached) = serde_json::from_str::<EcbRatesCache>(&raw) {
            if now.saturating_sub(cached.fetched_at_unix) <= ECB_CACHE_MAX_AGE_SECS {
                let converted = convert_with_rates(amount, from, to, &cached.rates_per_eur)?;
                return Ok((converted, cached.date, false));
            }
        }
    }

    let doc = fetch_validated_bytes(ECB_DAILY_RATES_URL, &[], &FetchPolicy::production_api()).await?;
    let xml = String::from_utf8_lossy(&doc.bytes);
    let (date, rates) = parse_ecb_daily_xml(&xml)?;
    let converted = convert_with_rates(amount, from, to, &rates)?;

    let cache = EcbRatesCache {
        fetched_at_unix: now,
        date: date.clone(),
        rates_per_eur: rates,
    };
    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(
        cache_path,
        serde_json::to_string_pretty(&cache).unwrap_or_default(),
    );
    Ok((converted, date, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_precedence_power_and_functions() {
        assert!((evaluate_expression("2 + 3 * 4").unwrap() - 14.0).abs() < 1e-12);
        assert!((evaluate_expression("(2 + 3) * 4").unwrap() - 20.0).abs() < 1e-12);
        assert!((evaluate_expression("2 ^ 3 ^ 2").unwrap() - 512.0).abs() < 1e-12);
        assert!((evaluate_expression("sqrt(144) + max(3, 7)").unwrap() - 19.0).abs() < 1e-12);
        assert!((evaluate_expression("1_000 / 8").unwrap() - 125.0).abs() < 1e-12);
        assert!(evaluate_expression("10 / 0").is_err());
        assert!(evaluate_expression("sqrt(-1)").is_err());
    }

    #[test]
    fn converts_physical_units_and_rejects_mismatched_dimensions_or_offline_currency() {
        let (f, label) = convert_physical_units(100.0, "C", "F").unwrap();
        assert_eq!(label, "°F");
        assert!((f - 212.0).abs() < 1e-9);

        let (km, _) = convert_physical_units(1.0, "mi", "km").unwrap();
        assert!((km - 1.609344).abs() < 1e-9);

        let (mib, _) = convert_physical_units(1.0, "GiB", "MiB").unwrap();
        assert!((mib - 1024.0).abs() < 1e-9);

        assert!(convert_physical_units(5.0, "kg", "km").is_err());
        assert!(convert_physical_units(100.0, "EUR", "USD").is_err());
    }

    #[test]
    fn parses_ecb_daily_xml_and_converts_cross_currencies() {
        let xml = r#"
        <gesmes:Envelope>
          <Cube>
            <Cube time='2026-12-20'>
              <Cube currency='USD' rate='1.10'/>
              <Cube currency='CZK' rate='25.30'/>
            </Cube>
          </Cube>
        </gesmes:Envelope>
        "#;
        let (date, rates) = parse_ecb_daily_xml(xml).unwrap();
        assert_eq!(date, "2026-12-20");
        let usd = convert_with_rates(10.0, "EUR", "USD", &rates).unwrap();
        assert!((usd - 11.0).abs() < 1e-9);
        let czk = convert_with_rates(11.0, "USD", "CZK", &rates).unwrap();
        assert!((czk - 253.0).abs() < 1e-9);
    }
}
