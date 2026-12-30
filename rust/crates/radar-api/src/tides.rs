//! `GET /api/tides/{lat}/{lon}` and `GET /api/tides/stations`: free, keyless NOAA CO-OPS
//! harmonic tide predictions (high/low table + hourly curve) and coastal station GeoJSON.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::{Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::params::Issues;
use crate::respond;
use crate::state::AppState;
use crate::upstream;

/// Station catalog cache TTL (24 hours).
pub const STATIONS_TTL_S: u64 = 86_400;
/// Per-station tide prediction cache TTL (60 minutes).
pub const TIDES_TTL_S: u64 = 3600;
/// Maximum distance from a query point to a NOAA tide station (150 km).
const MAX_STATION_KM: f64 = 150.0;
const TIMEOUT: Duration = Duration::from_secs(15);

/// One NOAA CO-OPS tide prediction station.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TideStation {
    /// NOAA station ID (e.g. `"9414290"` for San Francisco).
    pub id: String,
    /// Human-readable station name.
    pub name: String,
    /// Optional US state/territory code.
    pub state: String,
    /// Latitude in degrees.
    pub lat: f64,
    /// Longitude in degrees.
    pub lon: f64,
}

#[derive(Debug, Deserialize)]
struct CoopsStationsResponse {
    #[serde(default)]
    stations: Vec<CoopsStationRaw>,
}

#[derive(Debug, Deserialize)]
struct CoopsStationRaw {
    id: Option<String>,
    name: Option<String>,
    #[serde(default)]
    state: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct CoopsPredictionsResponse {
    #[serde(default)]
    predictions: Vec<CoopsPredictionRaw>,
}

#[derive(Debug, Deserialize)]
struct CoopsPredictionRaw {
    t: String,
    v: String,
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// Great-circle distance in kilometers (haversine).
#[must_use]
pub fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    const R_KM: f64 = 6371.0;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    2.0 * R_KM * a.sqrt().asin()
}

/// Nearest station within `max_km`, returning `(station, distance_km)`.
#[must_use]
pub fn nearest_station(
    stations: &[TideStation],
    lat: f64,
    lon: f64,
    max_km: f64,
) -> Option<(&TideStation, f64)> {
    let mut best: Option<(&TideStation, f64)> = None;
    for s in stations {
        let d = haversine_km(lat, lon, s.lat, s.lon);
        if d <= max_km && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((s, d));
        }
    }
    best
}

async fn load_stations(state: &AppState) -> Result<Arc<Vec<TideStation>>, ()> {
    state
        .tide_stations_cache
        .try_get_with((), async {
            let url = format!("{}/stations.json", state.config.noaa_coops_mdapi_base);
            let query = [("type", "tidepredictions".to_string())];
            let headers = [("User-Agent", state.config.nws_user_agent.as_str())];
            let fetched = upstream::get(
                "NOAA stations",
                &state.http,
                &url,
                &query,
                &headers,
                TIMEOUT,
            )
            .await
            .map_err(|_| ())?;
            if !fetched.is_success() {
                return Err(());
            }
            let parsed: CoopsStationsResponse =
                serde_json::from_slice(&fetched.body).map_err(|_| ())?;
            let list: Vec<TideStation> = parsed
                .stations
                .into_iter()
                .filter_map(|s| {
                    let id = s.id?.trim().to_string();
                    let name = s.name?.trim().to_string();
                    let lat = s.lat?;
                    let lon = s.lng?;
                    if id.is_empty() || !lat.is_finite() || !lon.is_finite() {
                        return None;
                    }
                    Some(TideStation {
                        id,
                        name,
                        state: s.state.unwrap_or_default().trim().to_string(),
                        lat,
                        lon,
                    })
                })
                .collect();
            Ok(Arc::new(list))
        })
        .await
        .map_err(|_| ())
}

async fn fetch_coops_series(
    state: &AppState,
    station_id: &str,
    begin: &str,
    end: &str,
    interval: &str,
) -> Result<Vec<Value>, ()> {
    let query: Vec<(&str, String)> = vec![
        ("product", "predictions".into()),
        ("application", "radar_ng".into()),
        ("begin_date", begin.into()),
        ("end_date", end.into()),
        ("datum", "MLLW".into()),
        ("station", station_id.into()),
        ("time_zone", "lst_ldt".into()),
        ("units", "english".into()),
        ("interval", interval.into()),
        ("format", "json".into()),
    ];
    let headers = [("User-Agent", state.config.nws_user_agent.as_str())];
    let fetched = upstream::get(
        "NOAA tides",
        &state.http,
        &state.config.noaa_coops_data_base,
        &query,
        &headers,
        TIMEOUT,
    )
    .await
    .map_err(|_| ())?;
    if !fetched.is_success() {
        return Err(());
    }
    let parsed: CoopsPredictionsResponse = serde_json::from_slice(&fetched.body).map_err(|_| ())?;
    let mut out = Vec::with_capacity(parsed.predictions.len());
    for p in parsed.predictions {
        let Ok(height_ft) = p.v.trim().parse::<f64>() else {
            continue;
        };
        if !height_ft.is_finite() {
            continue;
        }
        let mut obj = json!({
            "time": p.t,
            "height_ft": (height_ft * 100.0).round() / 100.0,
        });
        if let Some(kind) = p.kind {
            obj["type"] = Value::String(kind);
        }
        out.push(obj);
    }
    Ok(out)
}

async fn fetch_tides_for_station(
    state: &AppState,
    station: &TideStation,
    distance_km: f64,
) -> Result<Bytes, ()> {
    let now = Utc::now();
    let begin = now.format("%Y%m%d").to_string();
    let end_hilo = (now + ChronoDuration::days(15))
        .format("%Y%m%d")
        .to_string();
    let end_hourly = (now + ChronoDuration::days(3)).format("%Y%m%d").to_string();

    let (hilo_res, hourly_res) = tokio::join!(
        fetch_coops_series(state, &station.id, &begin, &end_hilo, "hilo"),
        fetch_coops_series(state, &station.id, &begin, &end_hourly, "h"),
    );
    let hilo = hilo_res?;
    let hourly = hourly_res.unwrap_or_default();
    let body = json!({
        "available": !hilo.is_empty() || !hourly.is_empty(),
        "station": {
            "id": station.id,
            "name": station.name,
            "state": station.state,
            "lat": station.lat,
            "lon": station.lon,
            "distance_km": (distance_km * 10.0).round() / 10.0,
        },
        "datum": "MLLW",
        "units": "ft",
        "hilo": hilo,
        "hourly": hourly,
    });
    Ok(respond::encode(&body))
}

/// `GET /api/tides/{lat}/{lon}`.
pub async fn get_tides(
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
    let Ok(stations) = load_stations(&state).await else {
        return respond::upstream_unavailable().into_response();
    };
    let Some((station, dist_km)) = nearest_station(&stations, lat, lon, MAX_STATION_KM) else {
        let body = respond::encode(&json!({
            "available": false,
            "reason": "no_nearby_station",
            "station": Value::Null,
            "datum": "MLLW",
            "units": "ft",
            "hilo": [],
            "hourly": [],
        }));
        return respond::json_bytes(
            StatusCode::OK,
            body,
            Some(&respond::public_max_age(TIDES_TTL_S)),
        )
        .into_response();
    };
    let cache_key = format!("{}:{}", station.id, Utc::now().format("%Y%m%d"));
    let station_owned = station.clone();
    match state
        .tides_cache
        .try_get_with(
            cache_key,
            fetch_tides_for_station(&state, &station_owned, dist_km),
        )
        .await
    {
        Ok(bytes) => respond::json_bytes(
            StatusCode::OK,
            bytes,
            Some(&respond::public_max_age(TIDES_TTL_S)),
        )
        .into_response(),
        Err(_) => respond::upstream_unavailable().into_response(),
    }
}

/// `GET /api/tides/stations`: GeoJSON FeatureCollection of NOAA tide prediction stations.
pub async fn get_tide_stations(State(state): State<AppState>) -> Response {
    let Ok(body) = state
        .tide_stations_geojson
        .try_get_with((), async {
            let stations = load_stations(&state).await?;
            let features: Vec<Value> = stations
                .iter()
                .map(|s| {
                    json!({
                        "type": "Feature",
                        "geometry": { "type": "Point", "coordinates": [s.lon, s.lat] },
                        "properties": {
                            "id": s.id,
                            "name": s.name,
                            "state": s.state,
                        }
                    })
                })
                .collect();
            Ok::<_, ()>(respond::encode(&json!({
                "type": "FeatureCollection",
                "features": features,
            })))
        })
        .await
    else {
        return respond::upstream_unavailable().into_response();
    };
    respond::json_bytes(
        StatusCode::OK,
        body,
        Some(&respond::public_max_age_swr(STATIONS_TTL_S, 3600)),
    )
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_station_respects_radius_and_picks_closest() {
        let stations = vec![
            TideStation {
                id: "9414290".into(),
                name: "San Francisco".into(),
                state: "CA".into(),
                lat: 37.806,
                lon: -122.465,
            },
            TideStation {
                id: "8518750".into(),
                name: "The Battery".into(),
                state: "NY".into(),
                lat: 40.700,
                lon: -74.014,
            },
        ];
        let (st, dist) = nearest_station(&stations, 37.77, -122.42, 150.0).unwrap();
        assert_eq!(st.id, "9414290");
        assert!(dist < 10.0);
        // Inland Michigan: >150 km from both coastal stations.
        assert!(nearest_station(&stations, 42.96, -85.67, 150.0).is_none());
    }
}
