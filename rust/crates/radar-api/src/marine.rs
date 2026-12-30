//! `GET /api/marine/{lat}/{lon}`: free, keyless Open-Meteo Marine API passthrough with a
//! 1-decimal rounded-cell cache (waves, swell, period, direction, sea surface temperature).

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use radar_core::pycompat::float_repr;
use serde_json::{Value, json};

use crate::forecast::cell_key;
use crate::params::Issues;
use crate::respond;
use crate::state::AppState;
use crate::upstream;

/// Cache TTL for marine wave forecasts (30 minutes).
pub const TTL_S: u64 = 1800;

const TIMEOUT: Duration = Duration::from_secs(15);

const CURRENT: &str = "wave_height,wave_direction,wave_period,wind_wave_height,swell_wave_height,swell_wave_direction,swell_wave_period,sea_surface_temperature";
const HOURLY: &str = "wave_height,wave_direction,wave_period,swell_wave_height,swell_wave_period,sea_surface_temperature";
const DAILY: &str = "wave_height_max,wave_direction_dominant,wave_period_max,swell_wave_height_max";

/// True when the upstream marine response carries at least one non-null wave reading.
fn has_marine_data(data: &Value) -> bool {
    let cur_wave = data
        .get("current")
        .and_then(|c| c.get("wave_height"))
        .is_some_and(|v| !v.is_null());
    let daily_wave = data
        .get("daily")
        .and_then(|d| d.get("wave_height_max"))
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| !v.is_null()));
    cur_wave || daily_wave
}

async fn fetch_marine(state: &AppState, glat: f64, glon: f64) -> Result<Bytes, ()> {
    let query: Vec<(&str, String)> = vec![
        ("latitude", float_repr(glat)),
        ("longitude", float_repr(glon)),
        ("current", CURRENT.into()),
        ("hourly", HOURLY.into()),
        ("daily", DAILY.into()),
        ("length_unit", "imperial".into()),
        ("timezone", "auto".into()),
        ("forecast_days", "15".into()),
    ];
    let fetched = upstream::get(
        "Open-Meteo marine",
        &state.http,
        &state.config.open_meteo_marine_base,
        &query,
        &[],
        TIMEOUT,
    )
    .await
    .map_err(|_| ())?;
    if !fetched.is_success() {
        return Err(());
    }
    let data = fetched.json().ok_or(())?;
    let available = has_marine_data(&data);
    let body = json!({
        "available": available,
        "latitude": glat,
        "longitude": glon,
        "marine": if available { data } else { Value::Null },
    });
    Ok(respond::encode(&body))
}

/// `GET /api/marine/{lat}/{lon}`.
pub async fn get_marine(
    State(state): State<AppState>,
    Path((lat_raw, lon_raw)): Path<(String, String)>,
) -> Response {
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
    let (glat, glon, key) = cell_key(lat, lon);
    match state
        .marine_cache
        .try_get_with(key, fetch_marine(&state, glat, glon))
        .await
    {
        Ok(bytes) => respond::json_bytes(
            StatusCode::OK,
            bytes,
            Some(&respond::public_max_age_swr(TTL_S, 600)),
        )
        .into_response(),
        Err(_) => respond::upstream_unavailable().into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_inland_null_marine_payloads() {
        let inland = json!({
            "current": { "wave_height": null },
            "daily": { "wave_height_max": [null, null] }
        });
        assert!(!has_marine_data(&inland));

        let coastal = json!({
            "current": { "wave_height": 3.4 },
            "daily": { "wave_height_max": [4.2, 3.8] }
        });
        assert!(has_marine_data(&coastal));
    }
}
