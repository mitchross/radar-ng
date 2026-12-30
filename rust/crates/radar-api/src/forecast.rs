//! `GET /api/forecast/{lat}/{lon}`: the Open-Meteo passthrough with a rounded-cell cache (spec 5.2).
//!
//! The point is rounded to one decimal (about 11 km). The upstream request and the cache key both
//! use the rounded values. Concurrent misses for one cell share one upstream request. The 200 body
//! is the Open-Meteo JSON, unchanged, cached encoded. Failures are
//! `502 {"error":"upstream_unavailable"}` with **no** `Cache-Control`. A 200 whose body is not JSON
//! is also a 502 (defect D5 fix; was 500). Missing or null current fields that clients
//! read (every requested one except `precipitation`) bypass the cache and return `no-store`, so partial model syncs do not delay fresh data.

use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use radar_core::pycompat::float_repr;
use radar_core::time::round_digits;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

use crate::params::Issues;
use crate::respond;
use crate::state::AppState;
use crate::upstream;

/// Timeout for one Open-Meteo request (client default 15 s).
const TIMEOUT: Duration = Duration::from_secs(15);

const CURRENT: &str = "temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m,wind_direction_10m,wind_gusts_10m,dew_point_2m,surface_pressure,precipitation";
const HOURLY: &str = "temperature_2m,precipitation,precipitation_probability,weather_code,wind_speed_10m,wind_gusts_10m,relative_humidity_2m,apparent_temperature,cloud_cover,snowfall";
const MINUTELY_15: &str = "temperature_2m,relative_humidity_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m,wind_direction_10m,wind_gusts_10m";
const DAILY: &str = "temperature_2m_max,temperature_2m_min,weather_code,precipitation_sum,precipitation_probability_max,uv_index_max,sunrise,sunset";

/// Why a forecast could not be produced.
#[derive(Debug)]
pub enum ForecastError {
    /// `lat`/`lon` outside the valid ranges (HTTP 422 `lat/lon out of range`).
    OutOfRange,
    /// Upstream failed or returned a non-JSON body (HTTP 502 `upstream_unavailable`).
    Upstream,
    /// Upstream answered with incomplete current data (HTTP 200, `no-store`, not cached).
    NoData(Bytes),
}

/// Supported free, keyless Open-Meteo forecast models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForecastModel {
    /// Open-Meteo automatic best-match blend (default, preserves legacy cache keys).
    BestMatch,
    /// ECMWF IFS 0.25° global model (4× daily, up to 15 days).
    EcmwfIfs025,
    /// NOAA GFS global model without the HRRR blend (4× daily, up to 16 days).
    GfsSeamless,
    /// DWD ICON Seamless global model (4× daily, up to 7 days).
    IconSeamless,
    /// NOAA HRRR 3 km CONUS rapid-refresh model (24× daily / hourly, 2–3 days).
    HrrrConus,
    /// NOAA NAM 3 km CONUS mesoscale model (4× daily, 2–3 days).
    NamConus,
}

impl ForecastModel {
    /// Models included in `GET /api/forecast/{lat}/{lon}/compare`.
    pub const COMPARE_SET: [ForecastModel; 4] = [
        ForecastModel::EcmwfIfs025,
        ForecastModel::GfsSeamless,
        ForecastModel::IconSeamless,
        ForecastModel::HrrrConus,
    ];

    /// Parse an optional `?model=` query parameter. `None`, `""`, or `"best_match"` selects the
    /// default blend.
    #[must_use]
    pub fn from_query(raw: Option<&str>) -> Option<Self> {
        match raw.map(str::trim) {
            None | Some("" | "best_match") => Some(Self::BestMatch),
            Some("ecmwf_ifs025") => Some(Self::EcmwfIfs025),
            Some("gfs_seamless") => Some(Self::GfsSeamless),
            Some("icon_seamless") => Some(Self::IconSeamless),
            Some("hrrr_conus") => Some(Self::HrrrConus),
            Some("nam_conus") => Some(Self::NamConus),
            _ => None,
        }
    }

    /// Canonical identifier used in query parameters and API responses.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::BestMatch => "best_match",
            Self::EcmwfIfs025 => "ecmwf_ifs025",
            Self::GfsSeamless => "gfs_seamless",
            Self::IconSeamless => "icon_seamless",
            Self::HrrrConus => "hrrr_conus",
            Self::NamConus => "nam_conus",
        }
    }

    /// Short display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::BestMatch => "Auto",
            Self::EcmwfIfs025 => "ECMWF",
            Self::GfsSeamless => "GFS",
            Self::IconSeamless => "ICON",
            Self::HrrrConus => "HRRR",
            Self::NamConus => "NAM",
        }
    }

    /// Approximate horizontal grid resolution in kilometers.
    #[must_use]
    pub const fn resolution_km(self) -> u16 {
        match self {
            Self::BestMatch | Self::HrrrConus | Self::NamConus => 3,
            Self::EcmwfIfs025 => 9,
            Self::IconSeamless => 13,
            Self::GfsSeamless => 22,
        }
    }

    /// Nominal forecast runs per day.
    #[must_use]
    pub const fn updates_per_day(self) -> u8 {
        match self {
            Self::BestMatch | Self::HrrrConus => 24,
            Self::EcmwfIfs025 | Self::GfsSeamless | Self::IconSeamless | Self::NamConus => 4,
        }
    }

    /// Forecast horizon requested from Open-Meteo (`forecast_days`).
    #[must_use]
    pub const fn forecast_days(self) -> u8 {
        match self {
            Self::BestMatch | Self::GfsSeamless => 16,
            Self::EcmwfIfs025 => 15,
            Self::IconSeamless => 7,
            Self::HrrrConus | Self::NamConus => 3,
        }
    }

    /// Value for Open-Meteo's `models` parameter (`None` keeps the default blend).
    #[must_use]
    pub const fn upstream_model(self) -> Option<&'static str> {
        match self {
            Self::BestMatch => None,
            Self::EcmwfIfs025 => Some("ecmwf_ifs025"),
            // Upstream `gfs_seamless` uses HRRR for the first two days, so it cannot check HRRR.
            Self::GfsSeamless => Some("gfs_global"),
            Self::IconSeamless => Some("icon_seamless"),
            Self::HrrrConus => Some("ncep_hrrr_conus"),
            Self::NamConus => Some("ncep_nam_conus"),
        }
    }
}

/// Optional query parameters for `GET /api/forecast/{lat}/{lon}`.
#[derive(Debug, Default, Deserialize)]
pub struct ForecastQuery {
    /// Forecast model id (e.g. `ecmwf_ifs025`, `gfs_seamless`, `icon_seamless`, `hrrr_conus`).
    pub model: Option<String>,
}

/// The rounded cell for a point: `round(x, 1)`, half to even.
#[must_use]
pub fn cell_key(lat: f64, lon: f64) -> (f64, f64, String) {
    let glat = round_digits(lat, 1);
    let glon = round_digits(lon, 1);
    let key = format!("{},{}", float_repr(glat), float_repr(glon));
    (glat, glon, key)
}

/// Cache key for a rounded cell and model. `BestMatch` keeps the bare cell key.
#[must_use]
pub fn model_cache_key(lat: f64, lon: f64, model: ForecastModel) -> (f64, f64, String) {
    let (glat, glon, base) = cell_key(lat, lon);
    let key = match model {
        ForecastModel::BestMatch => base,
        _ => format!("{base}:{}", model.id()),
    };
    (glat, glon, key)
}

/// Forecast body for a point, parsed, counted as one `forecast_requests_total` request (the
/// briefing path).
///
/// # Errors
/// [`ForecastError::OutOfRange`] for a bad point, [`ForecastError::Upstream`] for any upstream failure.
pub async fn forecast_for(state: &AppState, lat: f64, lon: f64) -> Result<Value, ForecastError> {
    state
        .metrics
        .counters
        .forecast_requests_total
        .fetch_add(1, Ordering::Relaxed);
    let body = match forecast_lookup(state, lat, lon).await {
        Ok(body) | Err(ForecastError::NoData(body)) => body,
        Err(e) => return Err(e),
    };
    serde_json::from_slice(&body).map_err(|_| ForecastError::Upstream)
}

/// Encoded forecast body for a point, from the cache or Open-Meteo (default blend).
///
/// # Errors
/// [`ForecastError::OutOfRange`] for a bad point, [`ForecastError::Upstream`] for any upstream failure,
/// [`ForecastError::NoData`] (with the body) when current data is incomplete.
pub async fn forecast_lookup(state: &AppState, lat: f64, lon: f64) -> Result<Bytes, ForecastError> {
    forecast_lookup_model(state, lat, lon, ForecastModel::BestMatch).await
}

/// Encoded forecast body for a point and model, from the cache or Open-Meteo. Does not count the
/// request: the caller does, exactly once, so `GET /api/forecast` is counted once (before
/// validation). A request that waited on another request's upstream call counts as a cache hit.
///
/// # Errors
/// [`ForecastError::OutOfRange`] for a bad point, [`ForecastError::Upstream`] for any upstream failure,
/// [`ForecastError::NoData`] (with the body) when current data is incomplete.
pub async fn forecast_lookup_model(
    state: &AppState,
    lat: f64,
    lon: f64,
    model: ForecastModel,
) -> Result<Bytes, ForecastError> {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err(ForecastError::OutOfRange);
    }
    let (glat, glon, key) = model_cache_key(lat, lon, model);
    let entry = crate::traces::dependency(
        "Forecast cache",
        state
            .forecast_cache
            .entry(key)
            .or_try_insert_with(fetch(state, glat, glon, model)),
        Result::is_err,
    )
    .await
    .map_err(|e| match &*e {
        ForecastError::NoData(body) => ForecastError::NoData(body.clone()),
        _ => ForecastError::Upstream,
    })?;
    if !entry.is_fresh() {
        state
            .metrics
            .counters
            .forecast_cache_hits_total
            .fetch_add(1, Ordering::Relaxed);
    }
    Ok(entry.into_value())
}

/// One Open-Meteo request for a rounded cell and model, encoded.
async fn fetch(
    state: &AppState,
    glat: f64,
    glon: f64,
    model: ForecastModel,
) -> Result<Bytes, ForecastError> {
    let mut query: Vec<(&str, String)> = vec![
        ("latitude", float_repr(glat)),
        ("longitude", float_repr(glon)),
        ("current", CURRENT.into()),
        ("hourly", HOURLY.into()),
        ("minutely_15", MINUTELY_15.into()),
        ("daily", DAILY.into()),
        ("temperature_unit", "fahrenheit".into()),
        ("wind_speed_unit", "mph".into()),
        ("precipitation_unit", "inch".into()),
        ("timezone", "auto".into()),
        ("forecast_days", model.forecast_days().to_string()),
    ];
    if let Some(m) = model.upstream_model() {
        query.push(("models", m.into()));
    }
    let fetched = upstream::get(
        "Open-Meteo forecast",
        &state.http,
        &state.config.open_meteo_base,
        &query,
        &[],
        TIMEOUT,
    )
    .await;
    let body = match fetched {
        Ok(f) if f.is_success() => f.json(),
        _ => None,
    };
    let Some(data) = body else {
        state
            .metrics
            .counters
            .forecast_upstream_errors_total
            .fetch_add(1, Ordering::Relaxed);
        return Err(ForecastError::Upstream);
    };
    let encoded = respond::encode(&data);
    if !current_complete(&data) {
        return Err(ForecastError::NoData(encoded));
    }
    Ok(encoded)
}

/// Whether every `current` field a client reads is present and non-null. `precipitation` is
/// requested in [`CURRENT`] (older app builds may read it) but no current client does, so a null
/// there must not keep the response out of the cache.
fn current_complete(data: &Value) -> bool {
    CURRENT
        .split(',')
        .filter(|f| *f != "precipitation")
        .all(|field| {
            data.get("current")
                .and_then(|current| current.get(field))
                .is_some_and(|v| !v.is_null())
        })
}

/// `GET /api/forecast/{lat}/{lon}[?model=...]`.
pub async fn get_forecast(
    State(state): State<AppState>,
    Path((lat_raw, lon_raw)): Path<(String, String)>,
    Query(query): Query<ForecastQuery>,
) -> Response {
    state
        .metrics
        .counters
        .forecast_requests_total
        .fetch_add(1, Ordering::Relaxed);
    let mut issues = Issues::new();
    let lat = issues.float("path", "lat", Some(&lat_raw));
    let lon = issues.float("path", "lon", Some(&lon_raw));
    if let Err(resp) = issues.finish() {
        return resp;
    }
    let (Some(lat), Some(lon)) = (lat, lon) else {
        return respond::internal_error();
    };
    let Some(model) = ForecastModel::from_query(query.model.as_deref()) else {
        return respond::detail(StatusCode::UNPROCESSABLE_ENTITY, "unknown forecast model")
            .into_response();
    };
    let ttl = state.config.forecast_ttl_s;
    let resp = match forecast_lookup_model(&state, lat, lon, model).await {
        Ok(data) => respond::json_bytes(StatusCode::OK, data, Some(&respond::public_max_age(ttl))),
        Err(ForecastError::OutOfRange) => {
            respond::detail(StatusCode::UNPROCESSABLE_ENTITY, "lat/lon out of range")
        }
        Err(ForecastError::Upstream) => respond::upstream_unavailable(),
        Err(ForecastError::NoData(data)) => {
            respond::json_bytes(StatusCode::OK, data, Some("no-store"))
        }
    };
    resp.into_response()
}

/// `GET /api/forecast/{lat}/{lon}/compare`: side-by-side comparison across ECMWF, GFS, ICON, and HRRR.
pub async fn get_forecast_compare(
    State(state): State<AppState>,
    Path((lat_raw, lon_raw)): Path<(String, String)>,
) -> Response {
    state
        .metrics
        .counters
        .forecast_requests_total
        .fetch_add(1, Ordering::Relaxed);
    let mut issues = Issues::new();
    let lat = issues.float("path", "lat", Some(&lat_raw));
    let lon = issues.float("path", "lon", Some(&lon_raw));
    if let Err(resp) = issues.finish() {
        return resp;
    }
    let (Some(lat), Some(lon)) = (lat, lon) else {
        return respond::internal_error();
    };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return respond::detail(StatusCode::UNPROCESSABLE_ENTITY, "lat/lon out of range")
            .into_response();
    }
    let (glat, glon, _) = cell_key(lat, lon);
    let [m0, m1, m2, m3] = ForecastModel::COMPARE_SET;
    let (r0, r1, r2, r3) = tokio::join!(
        forecast_lookup_model(&state, lat, lon, m0),
        forecast_lookup_model(&state, lat, lon, m1),
        forecast_lookup_model(&state, lat, lon, m2),
        forecast_lookup_model(&state, lat, lon, m3),
    );
    let results = [(m0, r0), (m1, r1), (m2, r2), (m3, r3)];
    let mut any_ok = false;
    let mut all_complete = true;
    let mut entries = Vec::with_capacity(results.len());
    for (model, res) in results {
        let (available, forecast) = match res {
            Ok(bytes) => {
                let parsed = serde_json::from_slice::<Value>(&bytes).ok();
                if parsed.is_some() {
                    any_ok = true;
                }
                (parsed.is_some(), parsed)
            }
            Err(ForecastError::NoData(bytes)) => {
                all_complete = false;
                let parsed = serde_json::from_slice::<Value>(&bytes).ok();
                if parsed.is_some() {
                    any_ok = true;
                }
                (parsed.is_some(), parsed)
            }
            Err(_) => {
                all_complete = false;
                (false, None)
            }
        };
        entries.push(json!({
            "id": model.id(),
            "label": model.label(),
            "resolution_km": model.resolution_km(),
            "updates_per_day": model.updates_per_day(),
            "max_days": model.forecast_days(),
            "available": available,
            "forecast": forecast,
        }));
    }
    if !any_ok {
        return respond::upstream_unavailable().into_response();
    }
    let body = respond::encode(&json!({
        "latitude": glat,
        "longitude": glon,
        "models": entries,
    }));
    let cc = if all_complete {
        Some(respond::public_max_age(state.config.forecast_ttl_s))
    } else {
        Some("no-store".to_string())
    };
    respond::json_bytes(StatusCode::OK, body, cc.as_deref()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_key_rounds_to_one_decimal_like_python() {
        // Spec 5.2 [V]: 42.96 -> 43.0, -85.67 -> -85.7.
        let (glat, glon, key) = cell_key(42.96, -85.67);
        assert_eq!(glat, 43.0);
        assert_eq!(glon, -85.7);
        assert_eq!(key, "43.0,-85.7");
    }

    #[test]
    fn model_query_and_cache_key_isolation() {
        assert_eq!(
            ForecastModel::from_query(None),
            Some(ForecastModel::BestMatch)
        );
        assert_eq!(
            ForecastModel::from_query(Some("ecmwf_ifs025")),
            Some(ForecastModel::EcmwfIfs025)
        );
        assert_eq!(ForecastModel::from_query(Some("unknown")), None);

        let (_, _, default_key) = model_cache_key(42.96, -85.67, ForecastModel::BestMatch);
        let (_, _, ecmwf_key) = model_cache_key(42.96, -85.67, ForecastModel::EcmwfIfs025);
        assert_eq!(default_key, "43.0,-85.7");
        assert_eq!(ecmwf_key, "43.0,-85.7:ecmwf_ifs025");
        assert_eq!(ForecastModel::BestMatch.forecast_days(), 16);
        assert_eq!(ForecastModel::EcmwfIfs025.forecast_days(), 15);
        // The client id stays; upstream must be the model that does not embed HRRR.
        assert_eq!(ForecastModel::GfsSeamless.id(), "gfs_seamless");
        assert_eq!(
            ForecastModel::GfsSeamless.upstream_model(),
            Some("gfs_global")
        );
    }

    #[test]
    fn null_in_an_unread_current_field_is_still_complete() {
        let mut data = serde_json::json!({"current": {
            "temperature_2m": 61.4, "relative_humidity_2m": 70, "apparent_temperature": 60.2,
            "weather_code": 61, "wind_speed_10m": 8.2, "wind_direction_10m": 0,
            "wind_gusts_10m": 15.1, "dew_point_2m": 51.5, "surface_pressure": 1013.2,
            "precipitation": null,
        }});
        assert!(current_complete(&data));
        data["current"]["precipitation"] = Value::Null;
        data["current"]["wind_gusts_10m"] = Value::Null;
        assert!(!current_complete(&data));
    }
}
