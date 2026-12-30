//! Pressure isobars (`GET /api/isobars`) and upper-air altitude levels (`GET /api/altitude/{lat}/{lon}`).
//!
//! Both use free, keyless Open-Meteo endpoints with in-memory caching:
//! - `/api/isobars`: samples a coarse synoptic grid of `pressure_msl` in one batched Open-Meteo
//!   request and runs pure-Rust marching squares at 4 hPa intervals, returning GeoJSON `LineString`
//!   contours and `H`/`L` center markers.
//! - `/api/altitude/{lat}/{lon}`: returns current wind speed, wind direction, and temperature at
//!   Surface, 850 hPa (~5k ft), 700 hPa (~10k ft), 500 hPa (~18k ft), and 300 hPa (~30k ft).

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

/// Cache TTL for synoptic isobars and upper-air altitude soundings (30 minutes).
pub const TTL_S: u64 = 1800;
const TIMEOUT: Duration = Duration::from_secs(15);

/// CONUS + surrounding waters synoptic grid for 4 hPa MSLP contours (7 × 11 = 77 points in 1 call).
const GRID_LATS: [f64; 7] = [24.0, 29.0, 34.0, 39.0, 44.0, 49.0, 54.0];
const GRID_LONS: [f64; 11] = [
    -126.0, -120.0, -114.0, -108.0, -102.0, -96.0, -90.0, -84.0, -78.0, -72.0, -66.0,
];
const CONTOUR_STEP_HPA: i32 = 4;

/// Pure-Rust marching squares over a regular `(lats, lons)` grid for one contour level.
#[must_use]
pub fn extract_isobar_segments(
    lats: &[f64],
    lons: &[f64],
    grid: &[Vec<f64>],
    level: f64,
) -> Vec<([f64; 2], [f64; 2])> {
    let rows = lats.len();
    let cols = lons.len();
    let mut segs = Vec::new();
    let interp = |a: f64, b: f64, va: f64, vb: f64| -> f64 {
        let denom = vb - va;
        if denom.abs() < 1e-9 {
            0.5 * (a + b)
        } else {
            a + ((level - va) / denom).clamp(0.0, 1.0) * (b - a)
        }
    };
    for r in 0..rows.saturating_sub(1) {
        for c in 0..cols.saturating_sub(1) {
            let v00 = grid[r][c];
            let v10 = grid[r][c + 1];
            let v11 = grid[r + 1][c + 1];
            let v01 = grid[r + 1][c];
            if !v00.is_finite() || !v10.is_finite() || !v11.is_finite() || !v01.is_finite() {
                continue;
            }
            let mask = (u8::from(v00 >= level))
                | (u8::from(v10 >= level) << 1)
                | (u8::from(v11 >= level) << 2)
                | (u8::from(v01 >= level) << 3);
            if mask == 0 || mask == 15 {
                continue;
            }
            let lat0 = lats[r];
            let lat1 = lats[r + 1];
            let lon0 = lons[c];
            let lon1 = lons[c + 1];
            // Edges: 0 = bottom (00-10), 1 = right (10-11), 2 = top (01-11), 3 = left (00-01)
            let edge = |e: u8| -> [f64; 2] {
                match e {
                    0 => [interp(lon0, lon1, v00, v10), lat0],
                    1 => [lon1, interp(lat0, lat1, v10, v11)],
                    2 => [interp(lon0, lon1, v01, v11), lat1],
                    _ => [lon0, interp(lat0, lat1, v00, v01)],
                }
            };
            let pairs: &[(u8, u8)] = match mask {
                1 | 14 => &[(3, 0)],
                2 | 13 => &[(0, 1)],
                3 | 12 => &[(3, 1)],
                4 | 11 => &[(1, 2)],
                5 => &[(3, 2), (0, 1)],
                6 | 9 => &[(0, 2)],
                7 | 8 => &[(3, 2)],
                10 => &[(3, 0), (1, 2)],
                _ => &[],
            };
            for &(a, b) in pairs {
                segs.push((edge(a), edge(b)));
            }
        }
    }
    segs
}

/// Build a GeoJSON FeatureCollection of 4 hPa isobars and local H/L centers from a regular grid.
#[must_use]
pub fn build_isobars_geojson(lats: &[f64], lons: &[f64], grid: &[Vec<f64>]) -> Value {
    let mut min_p = f64::INFINITY;
    let mut max_p = f64::NEG_INFINITY;
    for row in grid {
        for &v in row {
            if v.is_finite() {
                min_p = min_p.min(v);
                max_p = max_p.max(v);
            }
        }
    }
    let mut features = Vec::new();
    if min_p.is_finite() && max_p.is_finite() {
        let lo = ((min_p / f64::from(CONTOUR_STEP_HPA)).floor() as i32) * CONTOUR_STEP_HPA;
        let hi = ((max_p / f64::from(CONTOUR_STEP_HPA)).ceil() as i32) * CONTOUR_STEP_HPA;
        let mut level = lo;
        while level <= hi {
            let segs = extract_isobar_segments(lats, lons, grid, f64::from(level));
            for (p0, p1) in segs {
                features.push(json!({
                    "type": "Feature",
                    "geometry": { "type": "LineString", "coordinates": [p0, p1] },
                    "properties": { "kind": "isobar", "pressure_hpa": level }
                }));
            }
            level += CONTOUR_STEP_HPA;
        }
        // Local H / L pressure centers on interior grid points.
        for r in 1..lats.len().saturating_sub(1) {
            for c in 1..lons.len().saturating_sub(1) {
                let v = grid[r][c];
                if !v.is_finite() {
                    continue;
                }
                let mut is_max = true;
                let mut is_min = true;
                for dr in -1isize..=1 {
                    for dc in -1isize..=1 {
                        if dr == 0 && dc == 0 {
                            continue;
                        }
                        let nb = grid[(r as isize + dr) as usize][(c as isize + dc) as usize];
                        if !nb.is_finite() || nb >= v {
                            is_max = false;
                        }
                        if !nb.is_finite() || nb <= v {
                            is_min = false;
                        }
                    }
                }
                if is_max && v >= 1018.0 {
                    features.push(json!({
                        "type": "Feature",
                        "geometry": { "type": "Point", "coordinates": [lons[c], lats[r]] },
                        "properties": { "kind": "center", "label": "H", "pressure_hpa": v.round() as i32 }
                    }));
                } else if is_min && v <= 1008.0 {
                    features.push(json!({
                        "type": "Feature",
                        "geometry": { "type": "Point", "coordinates": [lons[c], lats[r]] },
                        "properties": { "kind": "center", "label": "L", "pressure_hpa": v.round() as i32 }
                    }));
                }
            }
        }
    }
    json!({
        "type": "FeatureCollection",
        "step_hpa": CONTOUR_STEP_HPA,
        "features": features,
    })
}

async fn fetch_isobars(state: &AppState) -> Result<Bytes, ()> {
    let mut lats_str = Vec::with_capacity(GRID_LATS.len() * GRID_LONS.len());
    let mut lons_str = Vec::with_capacity(GRID_LATS.len() * GRID_LONS.len());
    for &lat in &GRID_LATS {
        for &lon in &GRID_LONS {
            lats_str.push(format!("{lat:.1}"));
            lons_str.push(format!("{lon:.1}"));
        }
    }
    let query: Vec<(&str, String)> = vec![
        ("latitude", lats_str.join(",")),
        ("longitude", lons_str.join(",")),
        ("current", "pressure_msl".into()),
        ("forecast_days", "1".into()),
    ];
    let fetched = upstream::get(
        "Open-Meteo pressure",
        &state.http,
        &state.config.open_meteo_base,
        &query,
        &[],
        TIMEOUT,
    )
    .await
    .map_err(|_| ())?;
    if !fetched.is_success() {
        return Err(());
    }
    let body = fetched.json().ok_or(())?;
    let items = body.as_array().ok_or(())?;
    if items.len() != GRID_LATS.len() * GRID_LONS.len() {
        return Err(());
    }
    let mut grid = vec![vec![f64::NAN; GRID_LONS.len()]; GRID_LATS.len()];
    for (idx, item) in items.iter().enumerate() {
        let r = idx / GRID_LONS.len();
        let c = idx % GRID_LONS.len();
        if let Some(p) = item
            .get("current")
            .and_then(|cur| cur.get("pressure_msl"))
            .and_then(Value::as_f64)
        {
            grid[r][c] = p;
        }
    }
    Ok(respond::encode(&build_isobars_geojson(
        &GRID_LATS, &GRID_LONS, &grid,
    )))
}

/// `GET /api/isobars`: GeoJSON 4 hPa MSLP isobar contours and H/L pressure centers.
pub async fn get_isobars(State(state): State<AppState>) -> Response {
    match state
        .isobars_cache
        .try_get_with((), fetch_isobars(&state))
        .await
    {
        Ok(bytes) => {
            respond::json_bytes(StatusCode::OK, bytes, Some(&respond::public_max_age(TTL_S)))
                .into_response()
        }
        Err(_) => respond::upstream_unavailable().into_response(),
    }
}

const ALTITUDE_HOURLY: &str = "temperature_2m,wind_speed_10m,wind_direction_10m,temperature_850hPa,wind_speed_850hPa,wind_direction_850hPa,temperature_700hPa,wind_speed_700hPa,wind_direction_700hPa,temperature_500hPa,wind_speed_500hPa,wind_direction_500hPa,temperature_300hPa,wind_speed_300hPa,wind_direction_300hPa";

async fn fetch_altitude(state: &AppState, glat: f64, glon: f64) -> Result<Bytes, ()> {
    let query: Vec<(&str, String)> = vec![
        ("latitude", float_repr(glat)),
        ("longitude", float_repr(glon)),
        ("hourly", ALTITUDE_HOURLY.into()),
        ("temperature_unit", "fahrenheit".into()),
        ("wind_speed_unit", "mph".into()),
        ("timezone", "auto".into()),
        ("forecast_days", "1".into()),
    ];
    let fetched = upstream::get(
        "Open-Meteo pressure",
        &state.http,
        &state.config.open_meteo_base,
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
    let hourly = data.get("hourly").ok_or(())?;
    let first_num = |key: &str| -> Value {
        hourly
            .get(key)
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find(|v| !v.is_null()))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let levels = json!([
        {
            "id": "surface",
            "label": "Surface",
            "altitude_ft": 0,
            "pressure_hpa": 1013,
            "temp_f": first_num("temperature_2m"),
            "wind_mph": first_num("wind_speed_10m"),
            "wind_dir": first_num("wind_direction_10m"),
        },
        {
            "id": "850hpa",
            "label": "850 hPa",
            "altitude_ft": 5000,
            "pressure_hpa": 850,
            "temp_f": first_num("temperature_850hPa"),
            "wind_mph": first_num("wind_speed_850hPa"),
            "wind_dir": first_num("wind_direction_850hPa"),
        },
        {
            "id": "700hpa",
            "label": "700 hPa",
            "altitude_ft": 10000,
            "pressure_hpa": 700,
            "temp_f": first_num("temperature_700hPa"),
            "wind_mph": first_num("wind_speed_700hPa"),
            "wind_dir": first_num("wind_direction_700hPa"),
        },
        {
            "id": "500hpa",
            "label": "500 hPa",
            "altitude_ft": 18000,
            "pressure_hpa": 500,
            "temp_f": first_num("temperature_500hPa"),
            "wind_mph": first_num("wind_speed_500hPa"),
            "wind_dir": first_num("wind_direction_500hPa"),
        },
        {
            "id": "300hpa",
            "label": "300 hPa",
            "altitude_ft": 30000,
            "pressure_hpa": 300,
            "temp_f": first_num("temperature_300hPa"),
            "wind_mph": first_num("wind_speed_300hPa"),
            "wind_dir": first_num("wind_direction_300hPa"),
        },
    ]);
    Ok(respond::encode(&json!({
        "latitude": glat,
        "longitude": glon,
        "levels": levels,
    })))
}

/// `GET /api/altitude/{lat}/{lon}`: multi-altitude wind & temperature profile (Surface to 300 hPa).
pub async fn get_altitude(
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
        .altitude_cache
        .try_get_with(key, fetch_altitude(&state, glat, glon))
        .await
    {
        Ok(bytes) => {
            respond::json_bytes(StatusCode::OK, bytes, Some(&respond::public_max_age(TTL_S)))
                .into_response()
        }
        Err(_) => respond::upstream_unavailable().into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marching_squares_extracts_contours_and_high_center() {
        let lats = [30.0, 35.0, 40.0];
        let lons = [-100.0, -95.0, -90.0];
        let grid = vec![
            vec![1010.0, 1012.0, 1010.0],
            vec![1012.0, 1024.0, 1012.0],
            vec![1010.0, 1012.0, 1010.0],
        ];
        let fc = build_isobars_geojson(&lats, &lons, &grid);
        let features = fc["features"].as_array().unwrap();
        assert!(features.iter().any(|f| f["properties"]["kind"] == "isobar"));
        assert!(
            features
                .iter()
                .any(|f| f["properties"]["kind"] == "center" && f["properties"]["label"] == "H")
        );
    }
}
