use chrono::{Local, Timelike};
use sequoia_core::cache::cached_call;
use sequoia_core::config::AppConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_LAT: f64 = 19.4326;
const DEFAULT_LON: f64 = -99.1332;
const DEFAULT_CITY: &str = "CDMX";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeoInfo {
    pub lat: f64,
    pub lon: f64,
    pub city: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HourlyPoint {
    pub hour: String,
    pub temp: f64,
    pub precip_pct: i64,
    pub code: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeatherPayload {
    pub ok: bool,
    pub city: String,
    pub temp_c: f64,
    pub feels_c: f64,
    pub weather_code: i64,
    pub condition: String,
    pub is_day: bool,
    pub is_rain: bool,
    pub wind_kmh: f64,
    pub sunrise: String,
    pub sunset: String,
    pub hourly: Vec<HourlyPoint>,
}

impl Default for WeatherPayload {
    fn default() -> Self {
        Self {
            ok: false,
            city: DEFAULT_CITY.to_string(),
            temp_c: 0.0,
            feels_c: 0.0,
            weather_code: 0,
            condition: "Sin conexión".to_string(),
            is_day: true,
            is_rain: false,
            wind_kmh: 0.0,
            sunrise: "06:45".to_string(),
            sunset: "18:30".to_string(),
            hourly: Vec::new(),
        }
    }
}

pub fn wmo_condition(code: i64) -> (&'static str, bool) {
    match code {
        0 => ("Despejado", false),
        1 | 2 => ("Parcial", false),
        3 => ("Nublado", false),
        45 | 48 => ("Niebla", false),
        51 | 53 | 55 | 56 | 57 => ("Llovizna", true),
        61 | 63 | 66 => ("Lluvia ligera", true),
        65 | 67 | 80 | 81 | 82 => ("Lluvia", true),
        71 | 73 | 75 | 77 | 85 | 86 => ("Nieve", false),
        95 | 96 | 99 => ("Tormenta", true),
        _ => ("Variable", false),
    }
}

fn fetch_geo_ip() -> Result<GeoInfo, ()> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(3))
        .build();
    let resp = agent
        .get("https://ipwho.is/")
        .set("User-Agent", "SequoiaWidgets/1.0")
        .call()
        .map_err(|_| ())?;
    let val: Value = resp.into_json().map_err(|_| ())?;
    if val.get("success").and_then(|v| v.as_bool()) == Some(false) {
        return Err(());
    }
    let lat = val.get("latitude").and_then(|v| v.as_f64()).ok_or(())?;
    let lon = val.get("longitude").and_then(|v| v.as_f64()).ok_or(())?;
    let city = val
        .get("city")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_CITY)
        .to_string();
    Ok(GeoInfo { lat, lon, city })
}

fn resolve_geo(cfg: &AppConfig, force: bool) -> GeoInfo {
    if let (Some(lat), Some(lon)) = (cfg.weather_lat, cfg.weather_lon) {
        let city = if cfg.weather_city.trim().is_empty() {
            DEFAULT_CITY.to_string()
        } else {
            cfg.weather_city.trim().to_string()
        };
        return GeoInfo { lat, lon, city };
    }
    cached_call("geo", 7.0 * 86400.0, force, fetch_geo_ip).unwrap_or_else(|_| GeoInfo {
        lat: DEFAULT_LAT,
        lon: DEFAULT_LON,
        city: DEFAULT_CITY.to_string(),
    })
}

fn parse_hm_from_iso(raw: &str) -> Option<String> {
    let (_, time_part) = raw.split_once('T')?;
    let hm: String = time_part.chars().take(5).collect();
    if hm.len() == 5 && hm.as_bytes()[2] == b':' {
        Some(hm)
    } else {
        None
    }
}

fn fetch_weather_remote(cfg: &AppConfig, force: bool) -> Result<WeatherPayload, ()> {
    let geo = resolve_geo(cfg, force);
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,apparent_temperature,weather_code,is_day,wind_speed_10m&hourly=temperature_2m,precipitation_probability,weather_code&daily=sunrise,sunset&timezone=auto&forecast_days=2",
        geo.lat, geo.lon
    );
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let resp = agent
        .get(&url)
        .set("User-Agent", "SequoiaWidgets/1.0")
        .call()
        .map_err(|_| ())?;
    let data: Value = resp.into_json().map_err(|_| ())?;

    let cur = data.get("current").ok_or(())?;
    let temp_c = cur
        .get("temperature_2m")
        .and_then(|v| v.as_f64())
        .ok_or(())?;
    let feels_c = cur
        .get("apparent_temperature")
        .and_then(|v| v.as_f64())
        .unwrap_or(temp_c);
    let weather_code = cur.get("weather_code").and_then(|v| v.as_i64()).unwrap_or(0);
    let is_day = cur.get("is_day").and_then(|v| v.as_i64()).unwrap_or(1) == 1;
    let wind_kmh = cur
        .get("wind_speed_10m")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let (cond_str, is_rain) = wmo_condition(weather_code);

    let sunrise = data
        .pointer("/daily/sunrise/0")
        .and_then(|v| v.as_str())
        .and_then(parse_hm_from_iso)
        .unwrap_or_else(|| "06:45".to_string());
    let sunset = data
        .pointer("/daily/sunset/0")
        .and_then(|v| v.as_str())
        .and_then(parse_hm_from_iso)
        .unwrap_or_else(|| "18:30".to_string());

    let mut hourly = Vec::new();
    let now_hour_key = Local::now().format("%Y-%m-%dT%H").to_string();
    if let (Some(times), Some(temps)) = (
        data.pointer("/hourly/time").and_then(|v| v.as_array()),
        data.pointer("/hourly/temperature_2m")
            .and_then(|v| v.as_array()),
    ) {
        let precips = data
            .pointer("/hourly/precipitation_probability")
            .and_then(|v| v.as_array());
        let codes = data
            .pointer("/hourly/weather_code")
            .and_then(|v| v.as_array());
        let start_idx = times
            .iter()
            .position(|t| {
                t.as_str()
                    .map(|s| s.starts_with(&now_hour_key))
                    .unwrap_or(false)
            })
            .unwrap_or(0);

        for i in start_idx..(start_idx + 12).min(times.len()).min(temps.len()) {
            let t_str = times[i].as_str().unwrap_or("");
            let hour = t_str
                .split_once('T')
                .map(|(_, tp)| format!("{}h", &tp[..2.min(tp.len())]))
                .unwrap_or_default();
            let temp = (temps[i].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0;
            let precip_pct = precips
                .and_then(|a| a.get(i))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let code = codes
                .and_then(|a| a.get(i))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            hourly.push(HourlyPoint {
                hour,
                temp,
                precip_pct,
                code,
            });
        }
    }

    Ok(WeatherPayload {
        ok: true,
        city: geo.city,
        temp_c: (temp_c * 10.0).round() / 10.0,
        feels_c: (feels_c * 10.0).round() / 10.0,
        weather_code,
        condition: cond_str.to_string(),
        is_day,
        is_rain,
        wind_kmh: (wind_kmh * 10.0).round() / 10.0,
        sunrise,
        sunset,
        hourly,
    })
}

pub fn fetch_weather(cfg: &AppConfig, force: bool) -> WeatherPayload {
    cached_call("weather", 1200.0, force, || fetch_weather_remote(cfg, force))
        .unwrap_or_default()
}

fn parse_minutes(hm: &str, fallback: i32) -> i32 {
    let Some((h, m)) = hm.split_once(':') else {
        return fallback;
    };
    let Ok(hh) = h.parse::<i32>() else {
        return fallback;
    };
    let Ok(mm) = m.parse::<i32>() else {
        return fallback;
    };
    hh * 60 + mm
}

pub fn solar_context_at(weather: &WeatherPayload, now_mins: i32) -> Value {
    let sr = parse_minutes(&weather.sunrise, 6 * 60 + 45);
    let ss = parse_minutes(&weather.sunset, 18 * 60 + 30);

    let phase = if now_mins >= sr - 35 && now_mins < sr + 45 {
        "dawn"
    } else if now_mins >= sr + 45 && now_mins < ss - 60 {
        "day"
    } else if now_mins >= ss - 60 && now_mins < ss + 20 {
        "golden"
    } else if now_mins >= ss + 20 && now_mins < ss + 70 {
        "dusk"
    } else {
        "night"
    };

    let day_len = (ss - sr).max(60) as f64;
    let progress = if now_mins <= sr {
        0.0
    } else if now_mins >= ss {
        1.0
    } else {
        ((now_mins - sr) as f64 / day_len).clamp(0.0, 1.0)
    };

    json!({
        "phase": phase,
        "progress": (progress * 100.0).round() / 100.0,
        "sunrise": weather.sunrise,
        "sunset": weather.sunset,
    })
}

pub fn solar_context(weather: &WeatherPayload) -> Value {
    let now = Local::now();
    let now_mins = (now.hour() * 60 + now.minute()) as i32;
    solar_context_at(weather, now_mins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_solar_context_phases() {
        let w = WeatherPayload {
            sunrise: "07:00".to_string(),
            sunset: "19:00".to_string(),
            ..WeatherPayload::default()
        };
        assert_eq!(solar_context_at(&w, 6 * 60 + 45)["phase"], "dawn");
        assert_eq!(solar_context_at(&w, 12 * 60)["phase"], "day");
        assert_eq!(solar_context_at(&w, 18 * 60 + 30)["phase"], "golden");
        assert_eq!(solar_context_at(&w, 19 * 60 + 35)["phase"], "dusk");
        assert_eq!(solar_context_at(&w, 23 * 60)["phase"], "night");
        assert_eq!(solar_context_at(&w, 13 * 60)["progress"], 0.5);
    }

    #[test]
    fn test_wmo_condition_mapping() {
        assert_eq!(wmo_condition(0), ("Despejado", false));
        assert_eq!(wmo_condition(63), ("Lluvia ligera", true));
        assert_eq!(wmo_condition(95), ("Tormenta", true));
    }
}
