//! Full-year (365-day) on-demand historical radar & satellite archive:
//!
//! - `GET /api/archive/radar/times?date=YYYY-MM-DD`
//! - `GET /api/archive/satellite/times?date=YYYY-MM-DD`
//! - `GET /tiles/archive/radar/{time}/{z}/{x}/{y}.png` (free public IEM NEXRAD composite archive)
//! - `GET /tiles/archive/satellite/{time}/{z}/{x}/{y}.png` (free public NASA GIBS GOES GeoColor)

use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::json;

use crate::respond;
use crate::satellite;
use crate::state::AppState;
use crate::upstream;

/// Maximum lookback window for historical radar & satellite archive (Windy Premium parity: 1 year).
pub const MAX_ARCHIVE_DAYS: i64 = 365;
/// Archive frame cadence in minutes (10-min steps = 144 frames/day, matching GOES satellite).
pub const ARCHIVE_STEP_MIN: i64 = 10;
const RADAR_MAX_ZOOM: u8 = 10;
const TILE_TIMEOUT: Duration = Duration::from_secs(20);
const TILE_CC: &str = "public, max-age=86400, immutable";

/// Cache key for an archived radar tile: `(epoch_minute, z, x, y)`.
pub type ArchiveTileKey = (i64, u8, u32, u32);

#[derive(Debug, Default, Deserialize)]
pub struct ArchiveDateQuery {
    /// UTC calendar date `YYYY-MM-DD`. Defaults to yesterday UTC when omitted.
    pub date: Option<String>,
}

/// Parse and range-check an archive calendar date (`today - 365d ..= today`).
#[must_use]
pub fn parse_archive_date(raw: Option<&str>, now: DateTime<Utc>) -> Option<NaiveDate> {
    let today = now.date_naive();
    let date = match raw.map(str::trim) {
        None | Some("") => today - TimeDelta::days(1),
        Some(s) => NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?,
    };
    let oldest = today - TimeDelta::days(MAX_ARCHIVE_DAYS);
    if date < oldest || date > today {
        return None;
    }
    Some(date)
}

/// True when `at` falls within the past 365 days and is not in the future.
#[must_use]
pub fn archive_time_accepted(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let oldest = now - TimeDelta::days(MAX_ARCHIVE_DAYS + 1);
    at >= oldest && at <= now
}

/// Canonical 10-minute UTC frame timestamps for `date`, clipped at `now` if `date` is today.
#[must_use]
pub fn day_frames(date: NaiveDate, now: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let Some(start_naive) = date.and_hms_opt(0, 0, 0) else {
        return Vec::new();
    };
    let start = DateTime::<Utc>::from_naive_utc_and_offset(start_naive, Utc);
    let mut out = Vec::with_capacity(144);
    for step in 0..(24 * 60 / ARCHIVE_STEP_MIN) {
        let t = start + TimeDelta::minutes(step * ARCHIVE_STEP_MIN);
        if t > now {
            break;
        }
        out.push(t);
    }
    out
}

fn parse_tile_coords(z: &str, x: &str, ypng: &str, max_zoom: u8) -> Option<(u8, u32, u32)> {
    let y_str = ypng.strip_suffix(".png")?;
    let z: u8 = z.parse().ok()?;
    let x: u32 = x.parse().ok()?;
    let y: u32 = y_str.parse().ok()?;
    if z > max_zoom {
        return None;
    }
    let limit = 1u32 << z;
    if x >= limit || y >= limit {
        return None;
    }
    Some((z, x, y))
}

fn format_iso(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// `GET /api/archive/radar/times?date=YYYY-MM-DD`.
pub async fn get_radar_archive_times(
    State(state): State<AppState>,
    Query(query): Query<ArchiveDateQuery>,
) -> Response {
    if state.config.radar_archive_tile_base.is_empty() {
        return respond::detail(StatusCode::SERVICE_UNAVAILABLE, "radar archive disabled")
            .into_response();
    }
    let now = Utc::now();
    let Some(date) = parse_archive_date(query.date.as_deref(), now) else {
        return respond::detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "date must be YYYY-MM-DD within the past 365 days",
        )
        .into_response();
    };
    let times = day_frames(date, now);
    let frames: Vec<_> = times
        .iter()
        .map(|t| {
            let s = format_iso(*t);
            json!({ "timestamp": s, "path": s, "max_zoom": RADAR_MAX_ZOOM })
        })
        .collect();
    let body = respond::encode(&json!({
        "layer": "radar-archive",
        "date": date.format("%Y-%m-%d").to_string(),
        "max_days": MAX_ARCHIVE_DAYS,
        "tile_url_template": "/tiles/archive/radar/{path}/{z}/{x}/{y}.png",
        "frames": frames,
    }));
    respond::json_bytes(StatusCode::OK, body, Some(&respond::public_max_age(300))).into_response()
}

/// `GET /api/archive/satellite/times?date=YYYY-MM-DD`.
pub async fn get_satellite_archive_times(
    State(state): State<AppState>,
    Query(query): Query<ArchiveDateQuery>,
) -> Response {
    if state.config.gibs_wmts_base.is_empty() {
        return respond::detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "satellite archive disabled",
        )
        .into_response();
    }
    let now = Utc::now();
    let Some(date) = parse_archive_date(query.date.as_deref(), now) else {
        return respond::detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "date must be YYYY-MM-DD within the past 365 days",
        )
        .into_response();
    };
    // Prefer GIBS DescribeDomains for the chosen UTC day; fall back to canonical 10-min steps if
    // GIBS domain listing times out so tiles can still be probed directly.
    let times = match satellite::archive_domain_times(&state, date, now).await {
        Some(list) if !list.is_empty() => list,
        _ => day_frames(date, now),
    };
    let frames: Vec<_> = times
        .iter()
        .map(|t| {
            let s = format_iso(*t);
            json!({ "timestamp": s, "path": s, "max_zoom": satellite::MAX_ZOOM })
        })
        .collect();
    let body = respond::encode(&json!({
        "layer": "satellite-archive",
        "date": date.format("%Y-%m-%d").to_string(),
        "max_days": MAX_ARCHIVE_DAYS,
        "tile_url_template": "/tiles/archive/satellite/{path}/{z}/{x}/{y}.png",
        "frames": frames,
    }));
    respond::json_bytes(StatusCode::OK, body, Some(&respond::public_max_age(300))).into_response()
}

/// `GET /tiles/archive/radar/{time}/{z}/{x}/{y}.png`.
pub async fn get_radar_archive_tile(
    State(state): State<AppState>,
    Path((time, z, x, ypng)): Path<(String, String, String, String)>,
) -> Response {
    let (Some(at), Some((z, x, y))) = (
        satellite::parse_time(&time),
        parse_tile_coords(&z, &x, &ypng, RADAR_MAX_ZOOM),
    ) else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    if state.config.radar_archive_tile_base.is_empty() || !archive_time_accepted(at, Utc::now()) {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    }
    let key: ArchiveTileKey = (at.timestamp() / 60, z, x, y);
    let stamp = at.format("%Y%m%d%H%M").to_string();
    let base = state.config.radar_archive_tile_base.clone();
    let state_bg = state.clone();
    let loaded = state
        .archive_radar_tiles
        .try_get_with(key, async move {
            let url = format!("{base}/ridge::USCOMP-N0Q-{stamp}/{z}/{x}/{y}.png");
            let headers = [("User-Agent", state_bg.config.nws_user_agent.as_str())];
            let fetched = upstream::get(
                "Radar archive",
                &state_bg.http,
                &url,
                &[],
                &headers,
                TILE_TIMEOUT,
            )
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
            if !fetched.is_success() {
                return Err(fetched.status);
            }
            Ok::<Bytes, StatusCode>(fetched.body)
        })
        .await;
    match loaded {
        Ok(bytes) => (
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
            .into_response(),
        Err(status) if *status == StatusCode::NOT_FOUND => {
            respond::caddy_error(StatusCode::NOT_FOUND)
        }
        Err(_) => respond::caddy_error(StatusCode::BAD_GATEWAY),
    }
}

/// `GET /tiles/archive/satellite/{time}/{z}/{x}/{y}.png`.
pub async fn get_satellite_archive_tile(
    State(state): State<AppState>,
    Path((time, z, x, ypng)): Path<(String, String, String, String)>,
) -> Response {
    let (Some(at), Some((z, x, y))) = (
        satellite::parse_time(&time),
        parse_tile_coords(&z, &x, &ypng, satellite::MAX_ZOOM),
    ) else {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    };
    if state.config.gibs_wmts_base.is_empty() || !archive_time_accepted(at, Utc::now()) {
        return respond::caddy_error(StatusCode::NOT_FOUND);
    }
    satellite::serve_tile_for(&state, at, &time, z, x, y).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_date_accepts_365_day_window_and_rejects_future_or_older() {
        let now = DateTime::parse_from_rfc3339("2026-12-03T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            parse_archive_date(Some("2026-12-03"), now),
            NaiveDate::from_ymd_opt(2026, 12, 3)
        );
        assert_eq!(
            parse_archive_date(Some("2025-12-03"), now),
            NaiveDate::from_ymd_opt(2025, 12, 3)
        );
        // 366 days ago: rejected.
        assert!(parse_archive_date(Some("2025-12-02"), now).is_none());
        // Future date: rejected.
        assert!(parse_archive_date(Some("2026-12-04"), now).is_none());
    }

    #[test]
    fn day_frames_generates_144_steps_for_past_day() {
        let now = DateTime::parse_from_rfc3339("2026-12-03T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let past = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        assert_eq!(day_frames(past, now).len(), 144);
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        // 00:00 through 12:00 inclusive = 73 steps.
        assert_eq!(day_frames(today, now).len(), 73);
    }
}
