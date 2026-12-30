//! Continental North America composite & satellite precipitation proxies:
//!
//! - `radar-na`: Environment and Climate Change Canada (ECCC) GeoMet 1 km composite (`RADAR_1KM_RRAI`)
//!   served at `/tiles/radar-na/{time}/{z}/{x}/{y}.png` via WMS `GetMap` in `EPSG:3857` (z 2..=9).
//! - `precip-sat`: NASA GIBS IMERG 30-minute precipitation rate (`IMERG_Precipitation_Rate_30min`)
//!   served at `/tiles/precip-sat/{time}/{z}/{x}/{y}.png` via WMTS `GoogleMapsCompatible_Level6` (z 0..=6).
//!
//! Both reuse the upstream XML domain-polling pattern from `crate::satellite`, cache validated PNG
//! tiles in Moka (`state.radar_na_tiles`), and reject malformed timestamps, out-of-range zoom/coords,
//! or non-PNG upstream responses (such as WMS XML exceptions).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, NaiveDateTime, TimeDelta, Timelike, Utc};
use serde_json::{Value, json};

use crate::respond;
use crate::satellite::{TileError, format_time, parse_domain};
use crate::state::AppState;
use crate::upstream;

const ECCC_LAYER: &str = "RADAR_1KM_RRAI";
const ECCC_STYLE: &str = "RADARURPPRECIPR14-LINEAR";
const RADAR_NA_MIN_ZOOM: u8 = 2;
const RADAR_NA_MAX_ZOOM: u8 = 9;
const RADAR_NA_STEP_MIN: u32 = 6;
const RADAR_NA_WINDOW_S: i64 = 3 * 3600;
const RADAR_NA_ACCEPT_S: i64 = 4 * 3600;

const IMERG_LAYER: &str = "IMERG_Precipitation_Rate_30min";
const IMERG_MATRIX_SET: &str = "GoogleMapsCompatible_Level6";
const PRECIP_SAT_MIN_ZOOM: u8 = 2;
const PRECIP_SAT_MAX_ZOOM: u8 = 6;
const PRECIP_SAT_STEP_MIN: u32 = 30;
const PRECIP_SAT_WINDOW_S: i64 = 12 * 3600;
const PRECIP_SAT_ACCEPT_S: i64 = 16 * 3600;

const DOMAIN_REFRESH: Duration = Duration::from_secs(180);
const DOMAIN_RETRY: Duration = Duration::from_secs(60);
const COLD_WAIT: Duration = Duration::from_secs(3);
const DOMAIN_TIMEOUT: Duration = Duration::from_secs(10);
const TILE_TIMEOUT: Duration = Duration::from_secs(20);
const TILE_CC: &str = "public, max-age=86400, immutable";
const PNG_MAGIC: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const HALF_WORLD_M: f64 = 20_037_508.342_789_244;

/// Cache key: `(layer_kind, epoch_minutes, z, x, y)` where `0 = radar-na`, `1 = precip-sat`.
pub type TileKey = (u8, i64, u8, u32, u32);

const KIND_RADAR_NA: u8 = 0;
const KIND_PRECIP_SAT: u8 = 1;

/// Cached upstream frame-time list with single-flight background refresh.
#[derive(Default)]
pub struct DomainCache {
    times: std::sync::Mutex<DomainState>,
    refreshing: AtomicBool,
}

#[derive(Default)]
struct DomainState {
    times: Option<Arc<Vec<DateTime<Utc>>>>,
    fetched: Option<Instant>,
    attempted: Option<Instant>,
}

fn lock(m: &std::sync::Mutex<DomainState>) -> std::sync::MutexGuard<'_, DomainState> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Clone, Copy)]
enum Source {
    RadarNa,
    PrecipSat,
}

/// Canonical UTC timestamp aligned to `step_min`-minute intervals (`YYYY-MM-DDTHH:MM:00Z`).
#[must_use]
pub fn parse_step_time(segment: &str, step_min: u32) -> Option<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(segment, "%Y-%m-%dT%H:%M:%SZ").ok()?;
    let at = naive.and_utc();
    (format_time(at) == segment && at.second() == 0 && at.minute() % step_min == 0).then_some(at)
}

/// Strict `{z}/{x}/{y}.png` parser bounded by `0..=max_z` (no leading zeros).
#[must_use]
pub fn tile_parts(z: &str, x: &str, ypng: &str, min_z: u8, max_z: u8) -> Option<(u8, u32, u32)> {
    let y = ypng.strip_suffix(".png")?;
    let number = |s: &str| -> Option<u32> {
        let canonical = !s.is_empty()
            && s.len() <= 4
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s == "0" || !s.starts_with('0'));
        canonical.then(|| s.parse().ok()).flatten()
    };
    let zoom = u8::try_from(number(z)?)
        .ok()
        .filter(|v| *v >= min_z && *v <= max_z)?;
    let (xn, yn) = (number(x)?, number(y)?);
    let side = 1u32 << zoom;
    (xn < side && yn < side).then_some((zoom, xn, yn))
}

fn time_accepted(at: DateTime<Utc>, now: DateTime<Utc>, accept_window_s: i64) -> bool {
    at <= now + TimeDelta::minutes(5) && now - at <= TimeDelta::seconds(accept_window_s)
}

fn floor_to_step(at: DateTime<Utc>, step_min: i64) -> DateTime<Utc> {
    let step_s = step_min * 60;
    let floored = at.timestamp().div_euclid(step_s) * step_s;
    DateTime::<Utc>::from_timestamp(floored, 0).unwrap_or(at)
}

/// Extract ECCC WMS `<Dimension name="time" ...>...</Dimension>` body and expand via [`parse_domain`].
#[must_use]
pub fn parse_eccc_dimensions(xml: &str) -> BTreeSet<DateTime<Utc>> {
    let mut rest = xml;
    while let Some(pos) = rest.find("<Dimension") {
        let after = &rest[pos..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let header = &after[..tag_end];
        let content_start = tag_end + 1;
        let Some(close_rel) = after[content_start..].find("</Dimension>") else {
            break;
        };
        if header.contains("name=\"time\"") || header.contains("name='time'") {
            let body = after[content_start..content_start + close_rel].trim();
            if !body.is_empty() {
                let wrapped = format!("<Domain>{body}</Domain>");
                let parsed = parse_domain(&wrapped);
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
        rest = &after[content_start + close_rel + "</Dimension>".len()..];
    }
    BTreeSet::new()
}

/// EPSG:3857 `(min_x, min_y, max_x, max_y)` for Slippy Map `(z, x, y)`.
#[must_use]
pub fn tile_epsg3857_bbox(z: u8, x: u32, y: u32) -> (f64, f64, f64, f64) {
    let side = f64::from(1u32 << z);
    let span = (2.0 * HALF_WORLD_M) / side;
    let min_x = -HALF_WORLD_M + f64::from(x) * span;
    let max_x = min_x + span;
    let max_y = HALF_WORLD_M - f64::from(y) * span;
    let min_y = max_y - span;
    (min_x, min_y, max_x, max_y)
}

fn mercator_y(lat_deg: f64) -> f64 {
    let rad = lat_deg.clamp(-85.051_129, 85.051_129).to_radians();
    (std::f64::consts::FRAC_PI_4 + rad / 2.0).tan().ln() * HALF_WORLD_M / std::f64::consts::PI
}

/// True if the Web Mercator tile intersects ECCC North America radar composite bounds (`-171..-49, 16..68`).
#[must_use]
pub fn intersects_eccc_bounds(z: u8, x: u32, y: u32) -> bool {
    let (min_x, min_y, max_x, max_y) = tile_epsg3857_bbox(z, x, y);
    let bound_min_x = (-171.0 / 180.0) * HALF_WORLD_M;
    let bound_max_x = (-49.0 / 180.0) * HALF_WORLD_M;
    let bound_min_y = mercator_y(16.0);
    let bound_max_y = mercator_y(68.0);
    max_x >= bound_min_x && min_x <= bound_max_x && max_y >= bound_min_y && min_y <= bound_max_y
}

fn layer_json(
    times: &[DateTime<Utc>],
    id: &str,
    title: &str,
    kind: &str,
    source: &str,
    min_zoom: u8,
    max_zoom: u8,
) -> Value {
    let stamp = |t: &DateTime<Utc>| t.format("%Y-%m-%dT%H:%M:%S+00:00").to_string();
    let frames: Vec<Value> = times
        .iter()
        .map(|t| {
            json!({
                "timestamp": stamp(t),
                "path": format_time(*t),
                "palettes": [],
                "kind": "observation",
                "source": source,
                "min_zoom": min_zoom,
                "max_zoom": max_zoom,
            })
        })
        .collect();
    json!({
        "frames": frames,
        "timestamps": times.iter().map(stamp).collect::<Vec<_>>(),
        "latest": times.last().map(stamp),
        "palettes": [],
        "title": title,
        "kind": kind,
        "min_zoom": min_zoom,
        "max_zoom": max_zoom,
        "tile_url_template": format!("/tiles/{id}/{{path}}/{{z}}/{{x}}/{{y}}.png"),
    })
}

/// Add `radar-na` (ECCC) and `precip-sat` (NASA IMERG) to the manifest when frame times exist.
pub async fn with_layers(state: &AppState, manifest: Arc<Value>) -> Arc<Value> {
    let (radar_na, precip_sat) = tokio::join!(
        domain_times(state, Source::RadarNa),
        domain_times(state, Source::PrecipSat),
    );
    let has_na = radar_na.as_ref().is_some_and(|t| !t.is_empty());
    let has_sat = precip_sat.as_ref().is_some_and(|t| !t.is_empty());
    if !has_na && !has_sat {
        return manifest;
    }
    let mut value = (*manifest).clone();
    if let Some(layers) = value.get_mut("layers").and_then(Value::as_object_mut) {
        if let Some(times) = radar_na.filter(|t| !t.is_empty()) {
            layers.insert(
                "radar-na".into(),
                layer_json(
                    &times,
                    "radar-na",
                    "North America Radar (ECCC 1 km)",
                    "radar",
                    "eccc-radar",
                    RADAR_NA_MIN_ZOOM,
                    RADAR_NA_MAX_ZOOM,
                ),
            );
        }
        if let Some(times) = precip_sat.filter(|t| !t.is_empty()) {
            layers.insert(
                "precip-sat".into(),
                layer_json(
                    &times,
                    "precip-sat",
                    "Satellite Precipitation (NASA IMERG)",
                    "precip",
                    "nasa-imerg",
                    PRECIP_SAT_MIN_ZOOM,
                    PRECIP_SAT_MAX_ZOOM,
                ),
            );
        }
    }
    Arc::new(value)
}

async fn domain_times(state: &AppState, src: Source) -> Option<Arc<Vec<DateTime<Utc>>>> {
    let cache = match src {
        Source::RadarNa => {
            if !state.config.radar_na_enabled || state.config.eccc_geomet_url.is_empty() {
                return None;
            }
            &state.radar_na_domain
        }
        Source::PrecipSat => {
            if !state.config.precip_sat_enabled || state.config.gibs_wmts_base.is_empty() {
                return None;
            }
            &state.precip_sat_domain
        }
    };
    let (current, due) = {
        let st = lock(&cache.times);
        let fresh = st.fetched.is_some_and(|t| t.elapsed() < DOMAIN_REFRESH);
        let backing_off = st.attempted.is_some_and(|t| t.elapsed() < DOMAIN_RETRY);
        (st.times.clone(), !fresh && !backing_off)
    };
    if !due || cache.refreshing.swap(true, Ordering::AcqRel) {
        return current;
    }
    lock(&cache.times).attempted = Some(Instant::now());
    let task = tokio::spawn(refresh_domain(state.clone(), src));
    if current.is_some() {
        return current;
    }
    let _ = tokio::time::timeout(COLD_WAIT, task).await;
    lock(&cache.times).times.clone()
}

struct ClearFlag<'a>(&'a AtomicBool);
impl Drop for ClearFlag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

async fn refresh_domain(state: AppState, src: Source) {
    let cache = match src {
        Source::RadarNa => &state.radar_na_domain,
        Source::PrecipSat => &state.precip_sat_domain,
    };
    let _clear = ClearFlag(&cache.refreshing);
    let now = Utc::now();
    let parsed = match src {
        Source::RadarNa => {
            let query = [
                ("service", "WMS".into()),
                ("version", "1.3.0".into()),
                ("request", "GetCapabilities".into()),
                ("layer", ECCC_LAYER.into()),
            ];
            let Ok(fetched) = upstream::get(
                "Radar mosaic",
                &state.http,
                &state.config.eccc_geomet_url,
                &query,
                &[],
                DOMAIN_TIMEOUT,
            )
            .await
            else {
                return;
            };
            if !fetched.is_success() {
                return;
            }
            let Ok(xml) = std::str::from_utf8(&fetched.body) else {
                return;
            };
            let cutoff = now - TimeDelta::seconds(RADAR_NA_WINDOW_S);
            parse_eccc_dimensions(xml)
                .into_iter()
                .filter(|t| *t >= cutoff && *t <= now + TimeDelta::minutes(6))
                .collect::<Vec<_>>()
        }
        Source::PrecipSat => {
            let start = floor_to_step(
                now - TimeDelta::seconds(PRECIP_SAT_WINDOW_S),
                i64::from(PRECIP_SAT_STEP_MIN),
            );
            let end = now.with_second(0).unwrap_or(now);
            let url = format!(
                "{}/1.0.0/{IMERG_LAYER}/default/all/{IMERG_MATRIX_SET}/{}--{}.xml",
                state.config.gibs_wmts_base,
                format_time(start),
                format_time(end),
            );
            let Ok(fetched) =
                upstream::get("Radar mosaic", &state.http, &url, &[], &[], DOMAIN_TIMEOUT).await
            else {
                return;
            };
            if !fetched.is_success() {
                return;
            }
            let Ok(xml) = std::str::from_utf8(&fetched.body) else {
                return;
            };
            parse_domain(xml)
                .into_iter()
                .filter(|t| *t >= start && *t <= end)
                .collect::<Vec<_>>()
        }
    };
    let mut st = lock(&cache.times);
    st.times = Some(Arc::new(parsed));
    st.fetched = Some(Instant::now());
}

fn png_response(bytes: Bytes) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/png")),
            (header::CACHE_CONTROL, HeaderValue::from_static(TILE_CC)),
            (
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            ),
        ],
        bytes,
    )
        .into_response()
}

fn empty_tile_response() -> Response {
    (
        StatusCode::NO_CONTENT,
        [
            (header::CACHE_CONTROL, HeaderValue::from_static(TILE_CC)),
            (
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            ),
        ],
    )
        .into_response()
}

async fn fetch_cached_tile<F>(state: &AppState, key: TileKey, loader: F) -> Response
where
    F: std::future::Future<Output = Result<Bytes, TileError>>,
{
    match state.radar_na_tiles.try_get_with(key, loader).await {
        Ok(bytes) => png_response(bytes),
        Err(err) => match *err {
            TileError::Upstream(StatusCode::NOT_FOUND) => {
                respond::caddy_error(StatusCode::NOT_FOUND)
            }
            _ => respond::caddy_error(StatusCode::BAD_GATEWAY),
        },
    }
}

/// `GET /tiles/radar-na/{time}/{z}/{x}/{y}.png`.
pub async fn get_radar_na_tile(
    State(state): State<AppState>,
    Path((time, z, x, ypng)): Path<(String, String, String, String)>,
) -> Response {
    if !state.config.radar_na_enabled || state.config.eccc_geomet_url.is_empty() {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    }
    let (Some(at), Some((z, x, y))) = (
        parse_step_time(&time, RADAR_NA_STEP_MIN),
        tile_parts(&z, &x, &ypng, RADAR_NA_MIN_ZOOM, RADAR_NA_MAX_ZOOM),
    ) else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    if !time_accepted(at, Utc::now(), RADAR_NA_ACCEPT_S) {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    }
    if !intersects_eccc_bounds(z, x, y) {
        return empty_tile_response();
    }
    let key: TileKey = (KIND_RADAR_NA, at.timestamp() / 60, z, x, y);
    let (min_x, min_y, max_x, max_y) = tile_epsg3857_bbox(z, x, y);
    let bbox = format!("{min_x:.3},{min_y:.3},{max_x:.3},{max_y:.3}");
    let url = state.config.eccc_geomet_url.clone();
    let http = state.http.clone();
    fetch_cached_tile(&state, key, async move {
        let query = [
            ("service", "WMS".into()),
            ("version", "1.3.0".into()),
            ("request", "GetMap".into()),
            ("layers", ECCC_LAYER.into()),
            ("styles", ECCC_STYLE.into()),
            ("crs", "EPSG:3857".into()),
            ("bbox", bbox),
            ("width", "256".into()),
            ("height", "256".into()),
            ("format", "image/png".into()),
            ("transparent", "true".into()),
            ("time", time),
        ];
        let fetched = upstream::get("Radar mosaic", &http, &url, &query, &[], TILE_TIMEOUT)
            .await
            .map_err(|_| TileError::BadGateway)?;
        if !fetched.is_success() {
            return Err(TileError::Upstream(fetched.status));
        }
        if !fetched.body.starts_with(&PNG_MAGIC) {
            return Err(TileError::BadGateway);
        }
        Ok(fetched.body)
    })
    .await
}

/// `GET /tiles/precip-sat/{time}/{z}/{x}/{y}.png`.
pub async fn get_precip_sat_tile(
    State(state): State<AppState>,
    Path((time, z, x, ypng)): Path<(String, String, String, String)>,
) -> Response {
    if !state.config.precip_sat_enabled || state.config.gibs_wmts_base.is_empty() {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    }
    let (Some(at), Some((z, x, y))) = (
        parse_step_time(&time, PRECIP_SAT_STEP_MIN),
        tile_parts(&z, &x, &ypng, PRECIP_SAT_MIN_ZOOM, PRECIP_SAT_MAX_ZOOM),
    ) else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    if !time_accepted(at, Utc::now(), PRECIP_SAT_ACCEPT_S) {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    }
    let key: TileKey = (KIND_PRECIP_SAT, at.timestamp() / 60, z, x, y);
    let url = format!(
        "{}/{IMERG_LAYER}/default/{time}/{IMERG_MATRIX_SET}/{z}/{y}/{x}.png",
        state.config.gibs_wmts_base
    );
    let http = state.http.clone();
    fetch_cached_tile(&state, key, async move {
        let fetched = upstream::get("Radar mosaic", &http, &url, &[], &[], TILE_TIMEOUT)
            .await
            .map_err(|_| TileError::BadGateway)?;
        if !fetched.is_success() {
            return Err(TileError::Upstream(fetched.status));
        }
        if !fetched.body.starts_with(&PNG_MAGIC) {
            return Err(TileError::BadGateway);
        }
        Ok(fetched.body)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).expect("time").to_utc()
    }

    #[test]
    fn parses_eccc_wms_time_dimension_interval() {
        let xml = r#"
        <Layer>
          <Name>RADAR_1KM_RRAI</Name>
          <Dimension name="time" units="ISO8601" default="2026-12-16T23:06:00Z">2026-12-16T22:54:00Z/2026-12-16T23:06:00Z/PT6M</Dimension>
        </Layer>"#;
        let times: Vec<_> = parse_eccc_dimensions(xml).into_iter().collect();
        assert_eq!(
            times,
            vec![
                utc("2026-12-16T22:54:00Z"),
                utc("2026-12-16T23:00:00Z"),
                utc("2026-12-16T23:06:00Z"),
            ]
        );
    }

    #[test]
    fn validates_radar_na_six_minute_and_imerg_thirty_minute_times() {
        assert!(parse_step_time("2026-12-16T23:06:00Z", 6).is_some());
        assert!(parse_step_time("2026-12-16T23:07:00Z", 6).is_none());
        assert!(parse_step_time("2026-12-16T23:30:00Z", 30).is_some());
        assert!(parse_step_time("2026-12-16T23:15:00Z", 30).is_none());
    }

    #[test]
    fn epsg3857_bbox_and_eccc_bounds_reject_distant_continents() {
        // Zoom 4 tile covering Great Lakes / Ontario (4, 5, 5)
        let (min_x, min_y, max_x, max_y) = tile_epsg3857_bbox(4, 4, 5);
        assert!(min_x < max_x && min_y < max_y);
        assert!(intersects_eccc_bounds(4, 4, 5));
        // Tokyo tile at z=4 (14, 6) is completely outside ECCC North America bounds.
        assert!(!intersects_eccc_bounds(4, 14, 6));
    }

    #[test]
    fn tile_parts_enforces_zoom_bounds_and_canonical_coords() {
        assert_eq!(
            tile_parts("4", "3", "5.png", RADAR_NA_MIN_ZOOM, RADAR_NA_MAX_ZOOM),
            Some((4, 3, 5))
        );
        assert_eq!(
            tile_parts("1", "0", "0.png", RADAR_NA_MIN_ZOOM, RADAR_NA_MAX_ZOOM),
            None
        );
        assert_eq!(
            tile_parts("10", "0", "0.png", RADAR_NA_MIN_ZOOM, RADAR_NA_MAX_ZOOM),
            None
        );
        assert_eq!(
            tile_parts("4", "03", "5.png", RADAR_NA_MIN_ZOOM, RADAR_NA_MAX_ZOOM),
            None
        );
    }
}
