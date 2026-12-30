//! `GET /api/briefing` and `GET /api/alerts/explain`: optional LLM narration (spec 7, 7.5).
//!
//! Decoration only. Every failure answers `200 {"available":false,"reason":...}` with `no-store`,
//! so an LLM outage never breaks radar, forecast or alerts. The LLM is any OpenAI-compatible
//! `POST {LLM_BASE_URL}/chat/completions` server.
//!
//! Briefing single-flight: the first request for a key becomes the leader and publishes its result
//! on a `watch` channel. Followers wait on that channel. The leader drops its sender when done, so a
//! follower sees `None` (unavailable) if the leader failed or was cancelled.

use std::collections::hash_map::Entry;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, NaiveDateTime, Utc};
use radar_core::pycompat::{Style, dumps_value, float_repr, is_falsy, py_str};
use radar_core::time::{now_isoformat, round_digits, round_half_even};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::alerts::alerts_for;
use crate::forecast::{ForecastModel, forecast_for, forecast_lookup_model};
use crate::nowcast::nowcast_point;
use crate::params::{Issues, query_param};
use crate::respond;
use crate::snow::snow_for;
use crate::state::AppState;
use crate::upstream;

/// System prompt for the briefing.
pub const BRIEFING_SYSTEM: &str = r#"You narrate the weather for a personal radar app like a calm, sharp, zero-hype local meteorologist. Use ONLY the JSON facts given; never invent numbers, alerts, or storms. Lead plainly with any active alert or incoming storm. When snow_storm is present, name the heaviest dump window/hour, expected local accumulation, and practical impact (roads, blowing/drifting, snow weight). When upcoming_storms has a future system (days 2-14, like next Thursday), state plainly whether it looks small, moderate, or big, and if model_check shows models disagreeing, say it is too early to buy the hype. Do not infer lake effect or warnings. Use local clock times like 2:40 PM. Reply as JSON: {"headline": "<= 8 words", "body": "1-3 short plain sentences, <= 65 words", "hype_check": "optional 1 short anti-hype sentence on storm size or next-week model confidence, or empty string"}."#;

/// System prompt for the alert explainer (spec 7.5 + timing/impact summary).
pub const EXPLAIN_SYSTEM: &str = r#"You explain official NWS weather alerts to a regular person. Use ONLY the alert text given. Reply as JSON: {"what": "one plain sentence on what is happening and where", "timing": "optional short phrase for worst/peak timing from the alert text, or empty string", "impact": "optional short phrase for key local impacts (snow/wind/roads) from the alert text, or empty string", "do": "one plain sentence on what to do"}. No hype, no emojis."#;

/// WMO weather codes as labels.
const WMO: &[(i64, &str)] = &[
    (0, "clear"),
    (1, "mostly clear"),
    (2, "partly cloudy"),
    (3, "overcast"),
    (45, "fog"),
    (48, "freezing fog"),
    (51, "light drizzle"),
    (53, "drizzle"),
    (55, "heavy drizzle"),
    (61, "light rain"),
    (63, "rain"),
    (65, "heavy rain"),
    (66, "freezing rain"),
    (67, "heavy freezing rain"),
    (71, "light snow"),
    (73, "snow"),
    (75, "heavy snow"),
    (77, "snow grains"),
    (80, "rain showers"),
    (81, "heavy showers"),
    (82, "violent showers"),
    (85, "snow showers"),
    (86, "heavy snow showers"),
    (95, "thunderstorms"),
    (96, "thunderstorms with hail"),
    (99, "severe thunderstorms with hail"),
];

/// Earth radius used by the briefing's haversine (`6371.0`, not the storm module's `6371.0088`).
const EARTH_RADIUS_KM: f64 = 6371.0;

/// The incoming-storm search radius in kilometres.
const STORM_RADIUS_KM: f64 = 12.0;

/// Kilometres per hour to miles per hour, the factor the web and app use for their tracked-storm speed bound.
const KMH_TO_MPH: f64 = 0.621371;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unavailable(reason: &str) -> Response {
    respond::json(
        StatusCode::OK,
        &json!({ "available": false, "reason": reason }),
        Some("no-store"),
    )
}

fn ok_json(body: &Value, max_age: u64) -> Response {
    respond::json(
        StatusCode::OK,
        body,
        Some(&respond::public_max_age(max_age)),
    )
    .into_response()
}

/// `value` when it is present and truthy.
fn truthy(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !is_falsy(v))
}

/// `text` (empty for none) with whitespace collapsed and stripped, cut to `limit` characters.
#[must_use]
pub fn clean(value: Option<&Value>, limit: usize) -> String {
    let text = match truthy(value) {
        Some(v) => py_str(v),
        None => String::new(),
    };
    clean_text(&text, limit)
}

/// `_clean` for a string already in hand.
#[must_use]
pub fn clean_text(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

/// The WMO label for a weather code. Non-integral or missing codes are `unknown`.
#[must_use]
pub fn wmo_label(code: Option<&Value>) -> &'static str {
    let number = match code {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        _ => None,
    };
    let Some(number) = number else {
        return "unknown";
    };
    WMO.iter()
        .find(|(k, _)| *k == number)
        .map_or("unknown", |(_, label)| label)
}

/// Rounds a number (half to even, like Python's `round()`), `null` otherwise.
fn round_value(value: Option<&Value>) -> Value {
    match value {
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) if f.is_finite() => json!(round_half_even(f) as i64),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

/// A numeric field read as a float, with `default` when the key is absent.
fn float_field(obj: &Value, key: &str, default: f64) -> f64 {
    match obj.get(key) {
        None => default,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(default),
        Some(_) => default,
    }
}

/// Parse an Open-Meteo or radar timestamp. Offset-aware values keep their wall clock, and naive
/// values are taken as local, as `datetime.fromisoformat` does.
fn parse_wall(ts: &str) -> Option<(NaiveDateTime, bool)> {
    let normalized = ts.replace('Z', "+00:00");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&normalized) {
        return Some((dt.naive_local(), true));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, fmt) {
            return Some((naive, false));
        }
    }
    None
}

/// `_local(ts, offset)`: `%-I:%M %p` of the timestamp plus the UTC offset (naive stamps get no shift).
fn local_label(ts: &str, offset_s: i64) -> String {
    match parse_wall(ts) {
        Some((naive, aware)) => {
            let wall = if aware {
                naive + chrono::Duration::seconds(offset_s)
            } else {
                naive
            };
            wall.format("%-I:%M %p").to_string()
        }
        None => String::new(),
    }
}

/// `summarize_nowcast`: "dry" or the rain start, peak and end within the next hour.
#[must_use]
pub fn summarize_nowcast(points: &[Value], offset_s: i64) -> String {
    let dbz_of = |p: &Value| p.get("dbz").and_then(Value::as_f64).unwrap_or(-99.0);
    let wet: Vec<usize> = (0..points.len())
        .filter(|&i| dbz_of(&points[i]) >= 15.0)
        .collect();
    let Some(&first) = wet.first() else {
        return "dry for the next hour".to_string();
    };
    let last = *wet.last().unwrap_or(&first);
    let mut peak = first;
    for &i in &wet {
        if dbz_of(&points[i]) > dbz_of(&points[peak]) {
            peak = i;
        }
    }
    let stamp = |i: usize| {
        points[i]
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let mut parts = vec![
        format!("rain from about {}", local_label(stamp(first), offset_s)),
        format!(
            "peaking near {} at {} dBZ",
            local_label(stamp(peak), offset_s),
            round_half_even(dbz_of(&points[peak])) as i64
        ),
    ];
    if last + 1 < points.len() {
        parts.push(format!(
            "ending around {}",
            local_label(stamp(last + 1), offset_s)
        ));
    }
    parts.join(", ")
}

/// Great-circle distance in kilometres (`_haversine_km`).
#[must_use]
pub fn haversine_km(lon1: f64, lat1: f64, lon2: f64, lat2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let h = ((p2 - p1) / 2.0).sin().powi(2)
        + p1.cos() * p2.cos() * ((lon2 - lon1).to_radians() / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_KM * h.sqrt().min(1.0).asin()
}

/// `incoming_storm`: the soonest tracked cell whose next-hour path passes within 12 km of the point.
#[must_use]
pub fn incoming_storm(storms: &Value, lat: f64, lon: f64) -> Option<Value> {
    let features = storms.get("features").and_then(Value::as_array)?;
    let mut best: Option<(i64, Value)> = None;
    for feature in features {
        let Some(coords) = feature
            .get("geometry")
            .and_then(|g| g.get("coordinates"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let (Some(clon), Some(clat)) = (
            coords.first().and_then(Value::as_f64),
            coords.get(1).and_then(Value::as_f64),
        ) else {
            continue;
        };
        let Some(props) = feature.get("properties").filter(|p| p.is_object()) else {
            continue;
        };
        let vector = truthy(props.get("tracking_vector"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let history = props
            .get("track_history")
            .and_then(Value::as_array)
            .map_or_default(Vec::len);
        // Same test as the web and app: a history-backed fit moving 3 to 90 mph.
        let speed_mph = float_field(&vector, "speed_kmh", 0.0) * KMH_TO_MPH;
        let tracked = history >= 3
            && float_field(props, "tracking_confidence", 0.0) >= 0.4
            && (3.0..=90.0).contains(&speed_mph);
        for minutes in (0..=60i64).step_by(5) {
            if minutes > 0 && !tracked {
                break;
            }
            let h = minutes as f64 / 60.0;
            let east = float_field(&vector, "east_kmh", 0.0);
            let north = float_field(&vector, "north_kmh", 0.0);
            let plon = clon + east * h / f64::max(1e-6, 111.32 * clat.to_radians().cos());
            let plat = clat + north * h / 110.574;
            if haversine_km(plon, plat, lon, lat) <= STORM_RADIUS_KM {
                let candidate = json!({
                    "minutes": minutes,
                    "peak_dbz": round_half_even(float_field(props, "peak_dbz", 0.0)) as i64,
                    "speed_mph": round_half_even(float_field(&vector, "speed_kmh", 0.0) * 0.621) as i64,
                });
                if best.as_ref().is_none_or(|(m, _)| minutes < *m) {
                    best = Some((minutes, candidate));
                }
                break;
            }
        }
    }
    best.map(|(_, value)| value)
}

/// Summarize hyper-local snow storm timing, heaviest dump window, wind/drifting, and character.
#[must_use]
pub fn summarize_snow_storm(
    forecast: &Value,
    snow: Option<&Value>,
    now: DateTime<Utc>,
) -> Option<Value> {
    let offset = py_int_or_zero(forecast.get("utc_offset_seconds"));
    let snow = snow?;
    let hourly = snow.get("hourly");
    let times: Vec<DateTime<Utc>> = hourly
        .and_then(|h| h.get("time"))
        .and_then(Value::as_array)
        .map_or_default(|a| {
            a.iter()
                .filter_map(|t| {
                    t.as_str()
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                })
                .map(|dt| dt.with_timezone(&Utc))
                .collect()
        });
    let snowfall: Vec<Option<f64>> = hourly
        .and_then(|h| h.get("snowfall_in"))
        .and_then(Value::as_array)
        .map_or_default(|a| a.iter().map(Value::as_f64).collect());
    let temps: Vec<Option<f64>> = hourly
        .and_then(|h| h.get("temperature_f"))
        .and_then(Value::as_array)
        .map_or_default(|a| a.iter().map(Value::as_f64).collect());
    let winds: Vec<Option<f64>> = hourly
        .and_then(|h| h.get("wind_mph"))
        .and_then(Value::as_array)
        .map_or_default(|a| a.iter().map(Value::as_f64).collect());
    let gusts: Vec<Option<f64>> = hourly
        .and_then(|h| h.get("wind_gusts_mph"))
        .and_then(Value::as_array)
        .map_or_default(|a| a.iter().map(Value::as_f64).collect());

    let nbm_24 = snow.get("nbm_24h_in").and_then(Value::as_f64);
    let nbm_48 = snow.get("nbm_48h_in").and_then(Value::as_f64);
    let nbm_72 = snow.get("nbm_72h_in").and_then(Value::as_f64);
    let on_ground = snow.get("on_ground_in").and_then(Value::as_f64);
    let max_nbm = [nbm_24, nbm_48, nbm_72]
        .into_iter()
        .flatten()
        .fold(0.0_f64, f64::max);

    let future: Vec<(usize, DateTime<Utc>, f64)> = times
        .iter()
        .zip(snowfall.iter())
        .enumerate()
        .filter_map(|(i, (t, s))| {
            let amt = (*s)?;
            (*t > now && *t <= now + chrono::Duration::hours(72)).then_some((i, *t, amt.max(0.0)))
        })
        .collect();
    let total_om: f64 = future.iter().map(|(_, _, a)| *a).sum();
    if total_om < 0.1 && max_nbm < 0.1 && on_ground.unwrap_or(0.0) < 0.5 {
        return None;
    }

    let fmt_local = |dt: DateTime<Utc>| {
        (dt + chrono::Duration::seconds(offset))
            .naive_utc()
            .format("%A %-I:%M %p")
            .to_string()
    };

    let mut out = serde_json::Map::new();
    for (k, v) in [
        ("nbm_24h_in", nbm_24),
        ("nbm_48h_in", nbm_48),
        ("nbm_72h_in", nbm_72),
        ("on_ground_in", on_ground),
        (
            "past_24h_in",
            snow.get("past_24h_in").and_then(Value::as_f64),
        ),
        ("ice_72h_in", snow.get("ice_72h_in").and_then(Value::as_f64)),
    ] {
        if let Some(val) = v {
            out.insert(k.into(), json!(round_digits(val, 2)));
        }
    }
    if let Some(chance) = snow
        .get("chance")
        .filter(|c| c.as_array().is_some_and(|a| !a.is_empty()))
    {
        out.insert("chance".into(), chance.clone());
    }
    if !future.is_empty() {
        out.insert("total_72h_om_in".into(), json!(round_digits(total_om, 2)));
        let snowy: Vec<(usize, DateTime<Utc>, f64)> = future
            .iter()
            .copied()
            .filter(|(_, _, a)| *a > 0.0)
            .collect();
        if let Some(&(peak_i, peak_t, peak_rate)) = snowy.iter().max_by(|a, b| a.2.total_cmp(&b.2))
        {
            out.insert("peak_hour_ending".into(), json!(fmt_local(peak_t)));
            out.insert("peak_rate_in_hr".into(), json!(round_digits(peak_rate, 2)));

            // Best 3-hour rolling snow window.
            let mut best_win: Option<(DateTime<Utc>, DateTime<Utc>, f64)> = None;
            for w in future.windows(3) {
                let sum = w[0].2 + w[1].2 + w[2].2;
                if sum > 0.0 && best_win.is_none_or(|(_, _, b)| sum > b) {
                    best_win = Some((w[0].1 - chrono::Duration::hours(1), w[2].1, sum));
                }
            }
            if let Some((ws, we, sum)) = best_win {
                out.insert(
                    "heaviest_window".into(),
                    json!({
                        "start": fmt_local(ws),
                        "end": fmt_local(we),
                        "inches": round_digits(sum, 2),
                    }),
                );
            }

            let max_wind = snowy
                .iter()
                .filter_map(|(i, _, _)| winds.get(*i).copied().flatten())
                .reduce(f64::max);
            let max_gust = snowy
                .iter()
                .filter_map(|(i, _, _)| gusts.get(*i).copied().flatten())
                .reduce(f64::max);
            if let Some(w) = max_wind {
                out.insert(
                    "max_wind_mph_during_snow".into(),
                    json!(round_half_even(w) as i64),
                );
            }
            if let Some(g) = max_gust {
                out.insert(
                    "max_gust_mph_during_snow".into(),
                    json!(round_half_even(g) as i64),
                );
            }

            let snow_temps: Vec<f64> = snowy
                .iter()
                .filter_map(|(i, _, _)| temps.get(*i).copied().flatten())
                .collect();
            let char_temp = if !snow_temps.is_empty() {
                Some(snow_temps.iter().sum::<f64>() / snow_temps.len() as f64)
            } else {
                temps.get(peak_i).copied().flatten()
            };
            if let Some(tf) = char_temp {
                let label = if tf >= 31.0 {
                    "wet and heavy"
                } else if tf >= 24.0 {
                    "packing snow"
                } else if tf >= 15.0 {
                    "dry and powdery"
                } else {
                    "light and fluffy"
                };
                out.insert("snow_character".into(), json!(label));
            }
        }
    }
    Some(Value::Object(out))
}

#[derive(Debug, Clone)]
struct UpcomingStormSpan {
    start_naive: NaiveDateTime,
    end_naive: NaiveDateTime,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    kind: &'static str,
    total_snow_in: f64,
    total_rain_in: f64,
    peak_rate_in_hr: f64,
    max_wind_mph: f64,
    size: &'static str,
    days_out: i64,
}

fn snow_size_label(total_in: f64) -> &'static str {
    if total_in >= 10.0 {
        "major"
    } else if total_in >= 6.0 {
        "significant"
    } else if total_in >= 3.0 {
        "moderate"
    } else {
        "small"
    }
}

fn scan_upcoming_storms(forecast: &Value, now: DateTime<Utc>) -> Vec<UpcomingStormSpan> {
    let offset = py_int_or_zero(forecast.get("utc_offset_seconds"));
    let now_local = (now + chrono::Duration::seconds(offset)).naive_utc();
    let snow_is_inch = forecast
        .pointer("/hourly_units/snowfall")
        .and_then(Value::as_str)
        == Some("inch");
    let precip_is_inch = forecast
        .pointer("/hourly_units/precipitation")
        .and_then(Value::as_str)
        == Some("inch");
    let Some(hourly) = truthy(forecast.get("hourly")) else {
        return Vec::new();
    };
    let Some(times) = hourly.get("time").and_then(Value::as_array) else {
        return Vec::new();
    };
    let get_f = |k: &str, i: usize| -> Option<f64> {
        hourly
            .get(k)
            .and_then(Value::as_array)
            .and_then(|a| a.get(i))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
    };
    let get_i = |k: &str, i: usize| -> Option<i64> {
        hourly
            .get(k)
            .and_then(Value::as_array)
            .and_then(|a| a.get(i))
            .and_then(Value::as_i64)
    };

    #[derive(Clone, Copy)]
    struct HourSample {
        local: NaiveDateTime,
        utc: DateTime<Utc>,
        snow: f64,
        rain: f64,
        wind: f64,
        freezing: bool,
    }

    let min_t = now_local + chrono::Duration::hours(24);
    let max_t = now_local + chrono::Duration::hours(336);
    let samples: Vec<HourSample> = times
        .iter()
        .enumerate()
        .filter_map(|(i, tv)| {
            let (local, aware) = parse_wall(tv.as_str()?)?;
            let local_wall = if aware {
                local + chrono::Duration::seconds(offset)
            } else {
                local
            };
            if local_wall <= now_local || local_wall > max_t {
                return None;
            }
            let utc = (local_wall - chrono::Duration::seconds(offset)).and_utc();
            let snow = if snow_is_inch {
                get_f("snowfall", i).unwrap_or(0.0).max(0.0)
            } else {
                0.0
            };
            let rain = if precip_is_inch {
                get_f("precipitation", i).unwrap_or(0.0).max(0.0)
            } else {
                0.0
            };
            let wind = get_f("wind_speed_10m", i).unwrap_or(0.0).max(0.0);
            let code = get_i("weather_code", i).unwrap_or(-1);
            let freezing = matches!(code, 56 | 57 | 66 | 67);
            Some(HourSample {
                local: local_wall,
                utc,
                snow,
                rain,
                wind,
                freezing,
            })
        })
        .collect();

    // Group active snow bursts allowing <= 4 h breaks so one storm stays one entry.
    let mut spans: Vec<UpcomingStormSpan> = Vec::new();
    let mut snow_groups: Vec<Vec<HourSample>> = Vec::new();
    for s in samples.iter().copied().filter(|s| s.snow > 0.0) {
        if let Some(last) = snow_groups.last_mut()
            && let Some(prev) = last.last()
            && s.local - prev.local <= chrono::Duration::hours(4)
        {
            last.push(s);
        } else {
            snow_groups.push(vec![s]);
        }
    }
    for g in snow_groups {
        let total_snow: f64 = g.iter().map(|s| s.snow).sum();
        if total_snow < 1.0 {
            continue;
        }
        let peak_rate = g.iter().map(|s| s.snow).fold(0.0_f64, f64::max);
        let max_wind = g.iter().map(|s| s.wind).fold(0.0_f64, f64::max);
        let first = g[0];
        let last = g[g.len() - 1];
        let days_out = ((first.local - now_local).num_hours() as f64 / 24.0).round() as i64;
        spans.push(UpcomingStormSpan {
            start_naive: first.local - chrono::Duration::hours(1),
            end_naive: last.local,
            start_utc: first.utc - chrono::Duration::hours(1),
            end_utc: last.utc,
            kind: "snow",
            total_snow_in: round_digits(total_snow, 1),
            total_rain_in: 0.0,
            peak_rate_in_hr: round_digits(peak_rate, 2),
            max_wind_mph: round_half_even(max_wind),
            size: snow_size_label(total_snow),
            days_out: days_out.max(1),
        });
    }

    // Also pick up freezing rain, strong wind (>= 30 mph), or heavy rain (>= 1.0 in) events.
    let mut other_groups: Vec<Vec<HourSample>> = Vec::new();
    for s in samples
        .iter()
        .copied()
        .filter(|s| s.freezing || s.wind >= 30.0 || (s.snow == 0.0 && s.rain >= 0.35))
    {
        if let Some(last) = other_groups.last_mut()
            && let Some(prev) = last.last()
            && s.local - prev.local <= chrono::Duration::hours(2)
        {
            last.push(s);
        } else {
            other_groups.push(vec![s]);
        }
    }
    for g in other_groups {
        let has_ice = g.iter().any(|s| s.freezing);
        let max_wind = g.iter().map(|s| s.wind).fold(0.0_f64, f64::max);
        let total_rain: f64 = g.iter().map(|s| s.rain).sum();
        let (kind, size) = if has_ice {
            (
                "ice",
                if total_rain >= 0.25 {
                    "significant"
                } else {
                    "moderate"
                },
            )
        } else if total_rain >= 1.0 {
            (
                "rain",
                if total_rain >= 2.0 {
                    "significant"
                } else {
                    "moderate"
                },
            )
        } else if max_wind >= 30.0 {
            (
                "wind",
                if max_wind >= 45.0 {
                    "significant"
                } else {
                    "moderate"
                },
            )
        } else {
            continue;
        };
        let first = g[0];
        let last = g[g.len() - 1];
        let days_out = ((first.local - now_local).num_hours() as f64 / 24.0).round() as i64;
        spans.push(UpcomingStormSpan {
            start_naive: first.local,
            end_naive: last.local,
            start_utc: first.utc,
            end_utc: last.utc,
            kind,
            total_snow_in: 0.0,
            total_rain_in: round_digits(total_rain, 2),
            peak_rate_in_hr: 0.0,
            max_wind_mph: round_half_even(max_wind),
            size,
            days_out: days_out.max(1),
        });
    }

    // Scanning starts now, so a storm that crosses the 24 h mark keeps its real start and total.
    spans.retain(|s| s.end_naive >= min_t);
    spans.sort_by_key(|s| s.start_naive);
    spans.truncate(5);
    spans
}

/// Summarize notable storms 2–14 days out so the briefing can give an anti-hype long-range heads-up.
#[must_use]
pub fn summarize_upcoming_storms(forecast: &Value, now: DateTime<Utc>) -> Vec<Value> {
    scan_upcoming_storms(forecast, now)
        .into_iter()
        .map(|s| {
            let when = format!(
                "{} to {}",
                s.start_naive.format("%a %-m/%-d %-I %p"),
                s.end_naive.format("%a %-m/%-d %-I %p")
            );
            let mut obj = json!({
                "when": when,
                "days_out": s.days_out,
                "kind": s.kind,
                "size": s.size,
                "max_wind_mph": s.max_wind_mph as i64,
            });
            if s.total_snow_in > 0.0 {
                obj["total_snow_in"] = json!(s.total_snow_in);
                obj["peak_rate_in_hr"] = json!(s.peak_rate_in_hr);
            }
            if s.total_rain_in > 0.0 {
                obj["total_rain_in"] = json!(s.total_rain_in);
            }
            obj
        })
        .collect()
}

fn sum_model_in_window(
    model_fc: &Value,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    field: &str,
) -> Option<f64> {
    let unit_ok = model_fc
        .pointer(&format!("/hourly_units/{field}"))
        .and_then(Value::as_str)
        == Some("inch");
    if !unit_ok {
        return None;
    }
    let offset = py_int_or_zero(model_fc.get("utc_offset_seconds"));
    let hourly = model_fc.get("hourly")?;
    let times = hourly.get("time")?.as_array()?;
    let vals = hourly.get(field)?.as_array()?;
    let pad_start = start_utc - chrono::Duration::hours(6);
    let pad_end = end_utc + chrono::Duration::hours(6);
    let mut sum = 0.0_f64;
    // Hours past a model's horizon are missing or null. A partial total would read as disagreement.
    let mut last_value_at = None;
    for (i, t) in times.iter().enumerate() {
        let Some((naive, aware)) = t.as_str().and_then(parse_wall) else {
            continue;
        };
        let utc = if aware {
            naive.and_utc()
        } else {
            (naive - chrono::Duration::seconds(offset)).and_utc()
        };
        let Some(v) = vals
            .get(i)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        last_value_at = last_value_at.max(Some(utc));
        if utc >= pad_start && utc <= pad_end {
            sum += v.max(0.0);
        }
    }
    (last_value_at >= Some(end_utc)).then(|| round_digits(sum, 1))
}

fn model_agreement_label(ecmwf: f64, gfs: f64) -> &'static str {
    let lo = ecmwf.min(gfs);
    let hi = ecmwf.max(gfs);
    let spread = hi - lo;
    let ratio = hi / lo.max(0.2);
    if spread <= 1.5 || ratio <= 1.5 {
        "high"
    } else if (hi >= 4.0 && lo < 1.5) || (spread >= 3.0 && ratio >= 2.2) {
        "disagree"
    } else {
        "moderate"
    }
}

/// The facts object sent to the model in a fixed key order.
#[cfg(test)]
#[must_use]
pub fn build_facts(
    place: &str,
    forecast: &Value,
    nowcast: &Value,
    alerts: &[Value],
    storm: Option<Value>,
    now: DateTime<Utc>,
) -> Value {
    build_facts_with_snow(place, forecast, nowcast, alerts, storm, None, now)
}

/// The facts object sent to the model, optionally enriched with `/api/snow` and 14-day storm watch.
#[must_use]
pub fn build_facts_with_snow(
    place: &str,
    forecast: &Value,
    nowcast: &Value,
    alerts: &[Value],
    storm: Option<Value>,
    snow: Option<&Value>,
    now: DateTime<Utc>,
) -> Value {
    let offset = py_int_or_zero(forecast.get("utc_offset_seconds"));
    let cur = truthy(forecast.get("current"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let hourly = truthy(forecast.get("hourly"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let daily = truthy(forecast.get("daily"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let now_local = (now + chrono::Duration::seconds(offset)).naive_utc();

    let times: Vec<String> = hourly
        .get("time")
        .and_then(Value::as_array)
        .map_or_default(|a| {
            a.iter()
                .map(|t| t.as_str().unwrap_or("").to_string())
                .collect()
        });
    let now_hour = now_local.format("%Y-%m-%dT%H:00").to_string();
    let start = times
        .iter()
        .position(|t| t.as_str() >= now_hour.as_str())
        .unwrap_or(0);
    let series = |key: &str, i: usize| -> Value {
        hourly
            .get(key)
            .and_then(Value::as_array)
            .and_then(|a| a.get(i))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut next_hours: Vec<Value> = Vec::new();
    for i in (start..(start + 12).min(times.len())).step_by(3) {
        let time =
            parse_wall(&times[i]).map_or_default(|(naive, _)| naive.format("%-I %p").to_string());
        next_hours.push(json!({
            "time": time,
            "temp_f": round_value(Some(&series("temperature_2m", i))),
            "sky": wmo_label(Some(&series("weather_code", i))),
            "precipitation_in": series("precipitation", i),
        }));
    }
    let first = |key: &str| -> Value {
        daily
            .get(key)
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .cloned()
            .unwrap_or(Value::Null)
    };
    let points = nowcast
        .get("points")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty());
    let next_hour_radar = match points {
        Some(points) => summarize_nowcast(points, offset),
        None => "radar nowcast unavailable".to_string(),
    };
    let active: Vec<Value> = alerts
        .iter()
        .take(3)
        .map(|a| {
            let until = truthy(a.get("ends"))
                .or_else(|| truthy(a.get("expires")))
                .cloned()
                .unwrap_or(Value::Null);
            json!({ "event": a.get("event").cloned().unwrap_or(Value::Null), "until": until })
        })
        .collect();
    let mut facts = json!({
        "place": if place.is_empty() { "this spot" } else { place },
        "local_time": now_local.format("%A %-I:%M %p").to_string(),
        "now": {
            "temp_f": round_value(cur.get("temperature_2m")),
            "feels_like_f": round_value(cur.get("apparent_temperature")),
            "sky": wmo_label(cur.get("weather_code")),
            "wind_mph": round_value(cur.get("wind_speed_10m")),
            "gusts_mph": round_value(cur.get("wind_gusts_10m")),
        },
        "next_hour_radar": next_hour_radar,
        "incoming_storm": storm,
        "next_12_hours": next_hours,
        "today": {
            "high_f": round_value(Some(&first("temperature_2m_max"))),
            "low_f": round_value(Some(&first("temperature_2m_min"))),
            "precipitation_total_in": first("precipitation_sum"),
        },
        "active_alerts": active,
    });
    if forecast
        .pointer("/hourly_units/snowfall")
        .and_then(Value::as_str)
        == Some("inch")
    {
        let snow_hours: Vec<Value> = times.iter().enumerate().filter_map(|(i, stamp)| {
            let (end, _) = parse_wall(stamp)?;
            let amount = series("snowfall", i).as_f64()?;
            (end > now_local && end <= now_local + chrono::Duration::hours(24) && amount > 0.0)
                .then(|| json!({"hour_ending": end.format("%A %-I %p").to_string(), "inches": amount}))
        }).collect();
        if !snow_hours.is_empty() {
            facts["forecast_snowfall"] = Value::Array(snow_hours);
        }
    }
    if let Some(ss) = summarize_snow_storm(forecast, snow, now) {
        facts["snow_storm"] = ss;
    }
    let upcoming = summarize_upcoming_storms(forecast, now);
    if !upcoming.is_empty() {
        facts["upcoming_storms"] = Value::Array(upcoming);
    }
    facts
}

fn py_int_or_zero(value: Option<&Value>) -> i64 {
    radar_core::pycompat::py_int_or_zero(value).unwrap_or(0)
}

/// `_parse_json`: drop `<think>...</think>` spans, then parse from the first `{` to the last `}`.
#[must_use]
pub fn parse_reply(content: &str) -> Option<Value> {
    let stripped = strip_think(content);
    let text = stripped.trim();
    let first = text.find('{')?;
    let last = text.rfind('}')?;
    if last < first {
        return None;
    }
    match serde_json::from_str::<Value>(&text[first..=last]).ok()? {
        Value::Object(map) => Some(Value::Object(map)),
        _ => None,
    }
}

/// Remove non-overlapping `<think>.*?</think>` spans, as `re.sub(..., flags=re.S)` does.
fn strip_think(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<think>") {
        let after_open = &rest[start + "<think>".len()..];
        match after_open.find("</think>") {
            Some(end) => {
                out.push_str(&rest[..start]);
                rest = &after_open[end + "</think>".len()..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

fn breaker_allows(state: &AppState) -> bool {
    lock(&state.breaker).allow(Instant::now())
}

fn breaker_record(state: &AppState, ok: bool) {
    lock(&state.breaker).record(ok, Instant::now());
}

/// Positive, finite seconds for a `Duration`, falling back to 20 s for a bad configuration value.
fn llm_timeout(state: &AppState) -> Duration {
    Duration::try_from_secs_f64(state.config.llm_timeout_s).unwrap_or(Duration::from_secs(20))
}

/// Qwen4 still reasons at low effort and the reasoning counts against `max_tokens`, so this headroom sits on top of the answer budget.
const REASONING_HEADROOM: u32 = 1024;

/// One POST and reply parse. `None` on any failure. The caller records the breaker outcome.
async fn request_reply(
    state: &AppState,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Option<Value> {
    let url = format!("{}/chat/completions", state.config.llm_base_url);
    let body = json!({
        "model": state.config.llm_model,
        "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }],
        "max_tokens": max_tokens + REASONING_HEADROOM,
        "response_format": { "type": "json_object" },
        // Qwen4-35B-A3B thinking profile: huggingface.co/Qwen/Qwen4-35B-A3B#best-practices
        "temperature": 1.0,
        "top_p": 0.95,
        "top_k": 20,
        "min_p": 0.0,
        "chat_template_kwargs": { "reasoning_effort": "low" },
    });
    let mut req = state
        .http
        .post(&url)
        .timeout(llm_timeout(state))
        .json(&body);
    if !state.config.llm_api_key.is_empty() {
        req = req.bearer_auth(&state.config.llm_api_key);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let reply: Value = resp.json().await.ok()?;
    let content = reply
        .get("choices")?
        .get(0)?
        .get("message")?
        .get("content")?;
    let text = match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    parse_reply(&text)
}

/// `_chat`: one JSON-mode completion, or `None`. Never raises and never queues.
pub async fn chat(state: &AppState, system: &str, user: &str, max_tokens: u32) -> Option<Value> {
    if state.config.llm_base_url.is_empty() || !breaker_allows(state) {
        return None;
    }
    // Busy means skip, without touching the breaker (all slots in use).
    let _permit = state.llm_slots.try_acquire().ok()?;
    let parsed = crate::traces::remote(
        "LLM completion",
        request_reply(state, system, user, max_tokens),
        Option::is_none,
    )
    .await;
    breaker_record(state, parsed.is_some());
    parsed
}

/// Sensor and forecast inputs for one briefing. Each is best effort.
async fn gather(
    state: &AppState,
    lat: f64,
    lon: f64,
) -> (Value, Value, Value, Vec<Value>, Option<Value>) {
    let forecast = async {
        forecast_for(state, lat, lon)
            .await
            .unwrap_or_else(|_| json!({}))
    };
    let nowcast = async {
        nowcast_point(state, lat, lon)
            .await
            .map(|r| r.body)
            .unwrap_or_else(|_| json!({}))
    };
    let storms = async {
        let path = state.config.state_dir.join("storms.json");
        tokio::task::spawn_blocking(move || {
            radar_core::state_pg::read_doc_or_disk(&path, Some("storms.json"))
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .unwrap_or_else(|| json!({}))
        })
        .await
        .unwrap_or_else(|_| json!({}))
    };
    let alerts = async {
        let mut out: Vec<Value> = Vec::new();
        if let Ok(body) = alerts_for(state, lat, lon).await
            && let Some(features) = body.get("features").and_then(Value::as_array)
        {
            {
                for feature in features.iter().filter(|f| f.is_object()) {
                    out.push(
                        feature
                            .get("properties")
                            .cloned()
                            .unwrap_or_else(|| json!({})),
                    );
                }
            }
        }
        out
    };
    let snow = snow_for(state, lat, lon);
    tokio::join!(forecast, nowcast, storms, alerts, snow)
}

/// Removes this request's single-flight entry when the leader finishes, fails or is cancelled.
struct InflightGuard<'a> {
    state: &'a AppState,
    key: String,
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        lock(&self.state.inflight).remove(&self.key);
    }
}

/// The briefing body for a leader, or `None` when there is nothing to say.
async fn narrate(state: &AppState, lat: f64, lon: f64, place: &str) -> Option<Value> {
    let now = Utc::now();
    let (forecast, nowcast, storms, alerts, snow) = gather(state, lat, lon).await;
    truthy(forecast.get("current"))?;
    let storm = incoming_storm(&storms, lat, lon);
    let mut facts = build_facts_with_snow(
        place,
        &forecast,
        &nowcast,
        &alerts,
        storm,
        snow.as_ref(),
        now,
    );
    // For notable upcoming storms, cross-check ECMWF vs GFS (cached in forecast_cache) for anti-hype confidence.
    let spans = scan_upcoming_storms(&forecast, now);
    // The check compares snow or rain totals, which say nothing about a wind event.
    let checkable = spans.iter().enumerate().filter(|(_, s)| s.kind != "wind");
    if let Some((best_idx, best_span)) = checkable.max_by(|a, b| {
        a.1.total_snow_in
            .total_cmp(&b.1.total_snow_in)
            .then_with(|| a.1.total_rain_in.total_cmp(&b.1.total_rain_in))
    }) {
        let field = if best_span.kind == "snow" {
            "snowfall"
        } else {
            "precipitation"
        };
        let (ecmwf_res, gfs_res) = tokio::join!(
            forecast_lookup_model(state, lat, lon, ForecastModel::EcmwfIfs025),
            forecast_lookup_model(state, lat, lon, ForecastModel::GfsSeamless),
        );
        let ecmwf_val = ecmwf_res
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| sum_model_in_window(&v, best_span.start_utc, best_span.end_utc, field));
        let gfs_val = gfs_res
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| sum_model_in_window(&v, best_span.start_utc, best_span.end_utc, field));
        if let (Some(e), Some(g)) = (ecmwf_val, gfs_val)
            && let Some(arr) = facts
                .get_mut("upcoming_storms")
                .and_then(Value::as_array_mut)
            && let Some(target) = arr.get_mut(best_idx)
        {
            target["model_check"] = json!({
                "metric": field,
                "ecmwf_in": e,
                "gfs_in": g,
                "agreement": model_agreement_label(e, g),
            });
        }
    }
    let user = dumps_value(&facts, Style::Default, false);
    let reply = chat(state, BRIEFING_SYSTEM, &user, 260).await?;
    truthy(reply.get("body"))?;
    let hype_check = clean(reply.get("hype_check"), 220);
    let mut body = json!({
        "available": true,
        "headline": clean(reply.get("headline"), 80),
        "body": clean(reply.get("body"), 400),
        "generated_at": now_isoformat(),
        "model": state.config.llm_model,
    });
    if !hype_check.is_empty() {
        body["hype_check"] = json!(hype_check);
    }
    Some(body)
}

/// `GET /api/briefing?lat=&lon=&place=`.
pub async fn get_briefing(State(state): State<AppState>, uri: Uri) -> Response {
    let raw = uri.query();
    let mut issues = Issues::new();
    let lat = issues.float_in(
        "query",
        "lat",
        query_param(raw, "lat").as_deref(),
        -90.0,
        90.0,
    );
    let lon = issues.float_in(
        "query",
        "lon",
        query_param(raw, "lon").as_deref(),
        -180.0,
        180.0,
    );
    let place_raw = issues.string(
        "query",
        "place",
        query_param(raw, "place").as_deref(),
        Some(""),
        0,
        80,
    );
    if let Err(resp) = issues.finish() {
        return resp;
    }
    let (Some(lat), Some(lon), Some(place_raw)) = (lat, lon, place_raw) else {
        return respond::internal_error();
    };
    if state.config.llm_base_url.is_empty() {
        return unavailable("not_configured");
    }
    if !breaker_allows(&state) {
        return unavailable("llm_unavailable");
    }
    let place = clean_text(&place_raw, 60);
    let key = format!(
        "{},{},{}",
        float_repr(round_digits(lat, 1)),
        float_repr(round_digits(lon, 1)),
        place.to_lowercase()
    );
    if let Some(hit) = state.briefing_cache.get(&key) {
        return ok_json(&hit, 120);
    }

    // One LLM call per area, however many requests ask at once.
    // Check and insert under one lock: a waiter gets the existing receiver, else this request leads.
    let role = match lock(&state.inflight).entry(key.clone()) {
        Entry::Occupied(slot) => Err(slot.get().clone()),
        Entry::Vacant(slot) => {
            let (tx, rx) = watch::channel::<Option<Arc<Value>>>(None);
            slot.insert(rx);
            Ok(tx)
        }
    };
    let tx = match role {
        Ok(tx) => tx,
        Err(mut rx) => {
            let body: Option<Arc<Value>> = match rx.wait_for(|v| v.is_some()).await {
                Ok(v) => (*v).clone(),
                Err(_) => None,
            };
            return match body {
                Some(body) => respond::json(StatusCode::OK, &body, None),
                None => unavailable("llm_unavailable"),
            };
        }
    };
    let _guard = InflightGuard {
        state: &state,
        key: key.clone(),
    };
    let body = narrate(&state, lat, lon, &place).await.map(Arc::new);
    if let Some(body) = &body {
        state.briefing_cache.insert(key.clone(), body.clone());
    }
    tx.send_replace(body.clone());
    drop(tx);
    match body {
        Some(body) => ok_json(&body, 120),
        None => unavailable("llm_unavailable"),
    }
}

/// Extracts and validates the NWS alert identifier segment, rejecting path traversal and query injection.
fn parse_alert_id(id: &str) -> Option<&str> {
    let alert_id = if let Some(rest) = id.strip_prefix("https://api.weather.gov/alerts/") {
        rest
    } else if id.starts_with("urn:oid:") {
        id
    } else {
        return None;
    };
    if alert_id.is_empty() || alert_id == "." || alert_id == ".." {
        return None;
    }
    if !alert_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    {
        return None;
    }
    Some(alert_id)
}

/// The `properties` object of the NWS alert named by `alert_id`, or `None` on any failure.
async fn fetch_alert_properties(state: &AppState, alert_id: &str) -> Option<Value> {
    // D14: the detail base is configurable (NWS_ALERT_DETAIL_BASE). The default is the NWS host.
    let base = state.config.nws_alert_detail_base.trim_end_matches('/');
    let url = format!("{base}/{alert_id}");
    let headers = [
        ("User-Agent", state.config.nws_user_agent.as_str()),
        ("Accept", "application/geo+json"),
    ];
    let fetched = upstream::get(
        "NWS alert",
        &state.http,
        &url,
        &[],
        &headers,
        Duration::from_secs(8),
    )
    .await
    .ok()?;
    if !fetched.is_success() {
        return None;
    }
    let body = fetched.json()?;
    let object = body.as_object()?;
    Some(
        object
            .get("properties")
            .cloned()
            .unwrap_or_else(|| json!({})),
    )
}

/// `GET /api/alerts/explain?id=`.
pub async fn explain_alert(State(state): State<AppState>, uri: Uri) -> Response {
    let raw = uri.query();
    let mut issues = Issues::new();
    let id = issues.string(
        "query",
        "id",
        query_param(raw, "id").as_deref(),
        None,
        8,
        200,
    );
    if let Err(resp) = issues.finish() {
        return resp;
    }
    let Some(id) = id else {
        return respond::internal_error();
    };
    if state.config.llm_base_url.is_empty() {
        return unavailable("not_configured");
    }
    let Some(alert_id) = parse_alert_id(&id) else {
        return unavailable("bad_id");
    };
    let key = format!("alert:{id}");
    if let Some(hit) = state.briefing_cache.get(&key) {
        return ok_json(&hit, 600);
    }
    let Some(props) = fetch_alert_properties(&state, alert_id).await else {
        return unavailable("alert_unavailable");
    };
    let text = json!({
        "event": props.get("event").cloned().unwrap_or(Value::Null),
        "area": clean(props.get("areaDesc"), 300),
        "headline": props.get("headline").cloned().unwrap_or(Value::Null),
        "description": clean(props.get("description"), 1500),
        "instruction": clean(props.get("instruction"), 600),
        "ends": truthy(props.get("ends")).or_else(|| props.get("expires")).cloned().unwrap_or(Value::Null),
    });
    let user = dumps_value(&text, Style::Default, false);
    let reply = chat(&state, EXPLAIN_SYSTEM, &user, 200).await;
    let Some(reply) = reply.filter(|r| truthy(r.get("what")).is_some()) else {
        return unavailable("llm_unavailable");
    };
    let mut out = json!({
        "available": true,
        "what": clean(reply.get("what"), 300),
        "do": clean(reply.get("do"), 300),
        "model": state.config.llm_model,
    });
    let timing = clean(reply.get("timing"), 160);
    if !timing.is_empty() {
        out["timing"] = json!(timing);
    }
    let impact = clean(reply.get("impact"), 220);
    if !impact.is_empty() {
        out["impact"] = json!(impact);
    }
    let body = Arc::new(out);
    state.briefing_cache.insert(key, body.clone());
    ok_json(&body, 600)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn clean_collapses_and_truncates_by_characters() {
        assert_eq!(clean_text("  a \n b  ", 10), "a b");
        assert_eq!(clean_text("abcdef", 3), "abc");
        assert_eq!(clean(Some(&json!(0)), 10), "");
    }

    #[test]
    fn wmo_labels_and_unknown() {
        assert_eq!(wmo_label(Some(&json!(61))), "light rain");
        assert_eq!(wmo_label(Some(&json!(61.0))), "light rain");
        assert_eq!(wmo_label(Some(&json!(61.5))), "unknown");
        assert_eq!(wmo_label(None), "unknown");
    }

    #[test]
    fn nowcast_summary_dry_and_wet() {
        let dry = vec![json!({"timestamp": "2026-10-13T12:00:00+00:00", "dbz": 3})];
        assert_eq!(summarize_nowcast(&dry, 0), "dry for the next hour");
        let wet = vec![
            json!({"timestamp": "2026-10-13T12:00:00+00:00", "dbz": 5}),
            json!({"timestamp": "2026-10-13T12:05:00+00:00", "dbz": 20}),
            json!({"timestamp": "2026-10-13T12:10:00+00:00", "dbz": 38}),
            json!({"timestamp": "2026-10-13T12:15:00+00:00", "dbz": 22}),
            json!({"timestamp": "2026-10-13T12:20:00+00:00", "dbz": 4}),
        ];
        assert_eq!(
            summarize_nowcast(&wet, 0),
            "rain from about 12:05 PM, peaking near 12:10 PM at 38 dBZ, ending around 12:20 PM"
        );
    }

    #[test]
    fn storm_inside_radius_is_found_with_earliest_minute() {
        let storms = json!({"features": [{
            "geometry": {"type": "Point", "coordinates": [-85.0, 43.0]},
            "properties": {
                "track_history": [[0, -85.1, 42.9], [0, -85.05, 42.95], [0, -85.0, 43.0]],
                "tracking_confidence": 0.9,
                "peak_dbz": 57.4,
                "tracking_vector": {"east_kmh": 0, "north_kmh": -40, "speed_kmh": 40}
            }
        }]});
        // Place about 20 km south of the cell. The cell moves south at 40 km/h, so it is within 12 km
        // from minute 15 onward, and minute 10 is still 13 km away.
        let hit = incoming_storm(&storms, 42.82, -85.0).expect("hit");
        assert_eq!(hit["peak_dbz"], json!(57));
        assert_eq!(hit["speed_mph"], json!(25));
        assert!(hit["minutes"].as_i64().expect("minutes") > 0);
    }

    #[test]
    fn storm_with_speed_outside_web_bound_is_not_tracked() {
        let storm = |speed_kmh: f64| {
            json!({"features": [{
                "geometry": {"type": "Point", "coordinates": [-85.0, 43.0]},
                "properties": {
                    "track_history": [[0, -85.1, 42.9], [0, -85.05, 42.95], [0, -85.0, 43.0]],
                    "tracking_confidence": 0.9,
                    "tracking_vector": {"east_kmh": 0, "north_kmh": -speed_kmh, "speed_kmh": speed_kmh}
                }
            }]})
        };
        // About 13 km south of the cell. Any tracked storm moving 4 km/h or more gets within 12 km
        // inside the hour, so only the speed bound separates these. Web and app draw a track only
        // for 3 to 90 mph.
        assert!(incoming_storm(&storm(40.0), 42.88, -85.0).is_some());
        assert!(
            incoming_storm(&storm(4.0), 42.88, -85.0).is_none(),
            "about 2.5 mph is too slow"
        );
        assert!(
            incoming_storm(&storm(160.0), 42.88, -85.0).is_none(),
            "about 99 mph is too fast"
        );
    }

    #[test]
    fn untracked_cell_only_counts_now() {
        let storms = json!({"features": [{
            "geometry": {"type": "Point", "coordinates": [-85.0, 43.0]},
            "properties": {"track_history": [], "tracking_confidence": 0.0,
                           "tracking_vector": {"north_kmh": -40}}
        }]});
        // About 22 km south of the cell: a tracked cell would reach it, an untracked one does not move.
        assert!(incoming_storm(&storms, 42.8, -85.0).is_none());
        // At the cell itself the current-position check (minute 0) always counts.
        assert!(incoming_storm(&storms, 43.0, -85.0).is_some());
    }

    #[test]
    fn reply_parser_strips_think_and_requires_object() {
        let text = "<think>plan</think> ```json {\"headline\": \"Hi\", \"body\": \"x\"} ```";
        assert_eq!(parse_reply(text).expect("object")["headline"], json!("Hi"));
        assert!(parse_reply("[1,2]").is_none());
        assert!(parse_reply("no braces").is_none());
    }

    #[test]
    fn snow_facts_keep_future_snow_hours_only() {
        let now = "2026-12-14T11:30:00Z".parse().unwrap();
        let mut forecast = json!({"utc_offset_seconds": -18000, "hourly_units":{"snowfall":"inch"},
            "hourly":{"time":["2026-12-14T06:00","2026-12-14T07:00","2026-12-14T08:00","2026-12-14T09:00","2026-12-15T07:00"],
            "snowfall":[1,0.4,null,0,2]}});
        let facts = |f: &Value| build_facts("", f, &json!({}), &[], None, now);
        assert_eq!(
            facts(&forecast)["forecast_snowfall"],
            json!([{"hour_ending":"Monday 7 AM","inches":0.4}])
        );
        forecast["hourly_units"]["snowfall"] = json!("cm");
        assert!(facts(&forecast).get("forecast_snowfall").is_none());
    }

    #[test]
    fn facts_have_python_key_order_and_sky_labels() {
        let now = Utc
            .with_ymd_and_hms(2026, 10, 13, 12, 0, 0)
            .single()
            .expect("time");
        let forecast = json!({
            "utc_offset_seconds": -14400,
            "current": {"temperature_2m": 61.4, "weather_code": 61, "wind_speed_10m": 8.2},
            "hourly": {"time": ["2026-10-13T08:00", "2026-10-13T09:00", "2026-10-13T10:00", "2026-10-13T11:00"],
                       "temperature_2m": [50, 52, 55, 58], "weather_code": [0, 1, 61, 3],
                       "precipitation": [0.0, 0.01, 0.02, 0.0]},
            "daily": {"temperature_2m_max": [66.2], "temperature_2m_min": [52.0], "precipitation_sum": [0.3]}
        });
        let facts = build_facts("", &forecast, &json!({}), &[], None, now);
        let keys: Vec<&str> = facts
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            vec![
                "place",
                "local_time",
                "now",
                "next_hour_radar",
                "incoming_storm",
                "next_12_hours",
                "today",
                "active_alerts"
            ]
        );
        assert_eq!(facts["place"], json!("this spot"));
        assert_eq!(facts["now"]["sky"], json!("light rain"));
        assert_eq!(facts["now"]["temp_f"], json!(61));
        assert_eq!(facts["next_hour_radar"], json!("radar nowcast unavailable"));
        // 2026-10-13 is a Tuesday; 12:00 UTC at UTC-4 is 8:00 AM.
        assert_eq!(facts["local_time"], json!("Tuesday 8:00 AM"));
    }

    #[test]
    fn snow_storm_and_upcoming_storms_summarize_heavy_windows_and_long_range() {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 24, 15, 0, 0)
            .single()
            .unwrap();
        let forecast = json!({
            "utc_offset_seconds": -18000,
            "hourly_units": {"snowfall": "inch", "precipitation": "inch"},
            "hourly": {
                "time": [
                    "2026-12-31T14:00",
                    "2026-12-31T15:00",
                    "2026-12-31T18:00",
                    "2026-12-31T19:00"
                ],
                "temperature_2m": [25.0, 24.0, 22.0, 21.0],
                "weather_code": [73, 75, 73, 71],
                "precipitation": [0.2, 0.3, 0.1, 0.05],
                "snowfall": [2.0, 3.0, 1.5, 0.5],
                "wind_speed_10m": [18.0, 24.0, 20.0, 12.0]
            }
        });
        let snow = json!({
            "nbm_24h_in": 4.2,
            "nbm_72h_in": 6.5,
            "on_ground_in": 3.0,
            "hourly": {
                "time": [
                    "2026-12-24T16:00:00Z",
                    "2026-12-24T17:00:00Z",
                    "2026-12-24T18:00:00Z",
                    "2026-12-24T19:00:00Z"
                ],
                "snowfall_in": [0.3, 1.1, 1.4, 0.4],
                "temperature_f": [28.0, 27.0, 26.0, 25.0],
                "wind_mph": [15.0, 22.0, 26.0, 18.0],
                "wind_gusts_mph": [24.0, 34.0, 38.0, 25.0]
            }
        });
        let ss = summarize_snow_storm(&forecast, Some(&snow), now).expect("snow_storm");
        assert_eq!(ss["peak_rate_in_hr"], json!(1.4));
        assert_eq!(ss["heaviest_window"]["inches"], json!(2.9));
        assert_eq!(ss["max_gust_mph_during_snow"], json!(38));
        assert_eq!(ss["snow_character"], json!("packing snow"));

        let upcoming = summarize_upcoming_storms(&forecast, now);
        assert_eq!(upcoming.len(), 1);
        assert_eq!(upcoming[0]["kind"], json!("snow"));
        assert_eq!(upcoming[0]["total_snow_in"], json!(7.0));
        assert_eq!(upcoming[0]["size"], json!("significant"));
        assert_eq!(upcoming[0]["days_out"], json!(7));

        // Snow from +22 h to +26 h is one storm with its real start, not one cut at +24 h.
        let crossing = json!({
            "utc_offset_seconds": 0,
            "hourly_units": {"snowfall": "inch"},
            "hourly": {
                "time": ["2026-12-25T13:00", "2026-12-25T14:00", "2026-12-25T16:00", "2026-12-25T17:00"],
                "snowfall": [1.0, 1.0, 1.0, 1.0]
            }
        });
        let upcoming = summarize_upcoming_storms(&crossing, now);
        assert_eq!(upcoming.len(), 1);
        assert_eq!(
            upcoming[0]["when"],
            json!("Fri 12/25 12 PM to Fri 12/25 5 PM")
        );
        assert_eq!(upcoming[0]["total_snow_in"], json!(4.0));

        // A model that ends before the storm does gives no total.
        let start = now + chrono::Duration::hours(1);
        let model = |snow: Value| {
            json!({
                "hourly_units": {"snowfall": "inch"},
                "hourly": {"time": ["2026-12-24T16:00", "2026-12-24T17:00"], "snowfall": snow}
            })
        };
        let end = now + chrono::Duration::hours(2);
        let total = |snow| sum_model_in_window(&model(snow), start, end, "snowfall");
        assert_eq!(total(json!([1.0, 2.0])), Some(3.0));
        assert_eq!(total(json!([1.0, null])), None);

        assert_eq!(model_agreement_label(4.5, 5.1), "high");
        assert_eq!(model_agreement_label(3.0, 5.5), "moderate");
        assert_eq!(model_agreement_label(1.0, 8.2), "disagree");
    }

    #[test]
    fn parse_alert_id_rejects_traversal_and_query_injection() {
        assert_eq!(
            parse_alert_id("urn:oid:2.49.0.1.840.0.abc-123_4"),
            Some("urn:oid:2.49.0.1.840.0.abc-123_4")
        );
        assert_eq!(
            parse_alert_id("https://api.weather.gov/alerts/urn:oid:2.49.0.1.840.0.abc"),
            Some("urn:oid:2.49.0.1.840.0.abc")
        );
        assert!(parse_alert_id("https://api.weather.gov/alerts/..").is_none());
        assert!(parse_alert_id("https://api.weather.gov/alerts/.").is_none());
        assert!(parse_alert_id("https://api.weather.gov/alerts/a/b").is_none());
        assert!(parse_alert_id("https://api.weather.gov/alerts/x?foo=bar").is_none());
        assert!(parse_alert_id("urn:oid:x?foo=bar#frag").is_none());
        assert!(parse_alert_id("urn:oid:x%2f..").is_none());
    }
}
