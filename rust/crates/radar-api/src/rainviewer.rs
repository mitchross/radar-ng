//! RainViewer-compatible metadata and tile routes over RadarNG's existing MRMS, nowcast and
//! satellite frames (`docs/reference/rainviewer-compat.md`).

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::{Bytes, HttpBody};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::basemap::TileLookup;
use crate::manifest::{cached_manifest, etag_of, if_none_match_matches};
use crate::respond;
use crate::state::AppState;

const MAX_ZOOM: u32 = 12;
const TILE_PX: u32 = 256;
const EMPTY_TILE_CC: &str = "public, max-age=86400, immutable";
const WEATHER_MAPS_VERSION: &str = "2.0";

static TRANSPARENT_PNG: LazyLock<Bytes> = LazyLock::new(|| {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, TILE_PX, TILE_PX);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder
        .write_header()
        .expect("transparent PNG header encodes");
    let pixels = vec![0u8; (TILE_PX * TILE_PX * 4) as usize];
    writer
        .write_image_data(&pixels)
        .expect("transparent PNG pixels encode");
    writer.finish().expect("transparent PNG finishes");
    Bytes::from(out)
});

/// Tile routes registered outside the `/api` compression and rate-limit layers.
pub fn tile_router() -> Router<AppState> {
    Router::new()
        .route(
            "/v2/radar/past/{ts}/{size}/{z}/{x}/{y}/{color}/{options}",
            get(get_past_tile),
        )
        .route(
            "/v2/radar/nowcast/{anchor}/{ts}/{size}/{z}/{x}/{y}/{color}/{options}",
            get(get_nowcast_tile),
        )
        .route(
            "/v2/satellite/infrared/{ts}/{size}/{z}/{x}/{y}/{color}/{options}",
            get(get_satellite_tile),
        )
}

#[derive(Debug, Clone)]
struct FrameEntry {
    path: String,
    palettes: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct TileParams {
    z: u32,
    x: u32,
    y: u32,
    color: u8,
}

fn parse_unix_s(raw: &str) -> Option<i64> {
    let dt = DateTime::parse_from_rfc3339(raw).ok()?;
    Some(dt.timestamp())
}

fn frame_palettes(frame: &Value) -> Vec<String> {
    frame
        .get("palettes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn nowcast_anchor_unix(frame: &Value) -> Option<i64> {
    if let Some(issued) = frame.get("issued_at").and_then(Value::as_str)
        && let Some(ts) = parse_unix_s(issued)
    {
        return Some(ts);
    }
    let path = frame.get("path").and_then(Value::as_str)?;
    let anchor = path.strip_prefix("runs/")?.split('/').next()?;
    parse_unix_s(anchor)
}

fn layer_frames(manifest: &Value, layer: &str) -> Vec<Value> {
    manifest
        .get("layers")
        .and_then(|l| l.get(layer))
        .and_then(|l| l.get("frames"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn resolve_past_frame(manifest: &Value, ts: i64) -> Option<FrameEntry> {
    layer_frames(manifest, "radar").into_iter().find_map(|f| {
        let f_ts = parse_unix_s(f.get("timestamp")?.as_str()?)?;
        if f_ts != ts {
            return None;
        }
        let path = f.get("path").and_then(Value::as_str)?.to_owned();
        Some(FrameEntry {
            path,
            palettes: frame_palettes(&f),
        })
    })
}

fn resolve_nowcast_frame(manifest: &Value, anchor: i64, ts: i64) -> Option<FrameEntry> {
    layer_frames(manifest, "nowcast").into_iter().find_map(|f| {
        let f_ts = parse_unix_s(f.get("timestamp")?.as_str()?)?;
        let f_anchor = nowcast_anchor_unix(&f)?;
        if f_anchor != anchor || f_ts != ts {
            return None;
        }
        let path = f.get("path").and_then(Value::as_str)?.to_owned();
        Some(FrameEntry {
            path,
            palettes: frame_palettes(&f),
        })
    })
}

fn resolve_satellite_frame(manifest: &Value, ts: i64) -> Option<String> {
    layer_frames(manifest, "satellite")
        .into_iter()
        .find_map(|f| {
            let f_ts = parse_unix_s(f.get("timestamp")?.as_str()?)?;
            if f_ts != ts {
                return None;
            }
            f.get("path").and_then(Value::as_str).map(str::to_owned)
        })
}

fn map_color_scheme(color: u8, available: &[String]) -> &str {
    let preferred = match color {
        1 | 5 => "muted",
        3 | 7 | 8 => "vivid",
        _ => "classic",
    };
    if available.is_empty() || available.iter().any(|p| p == preferred) {
        preferred
    } else if available.iter().any(|p| p == "classic") {
        "classic"
    } else {
        available[0].as_str()
    }
}

fn parse_tile_params(
    size: &str,
    z: &str,
    x: &str,
    y: &str,
    color: &str,
    options: &str,
) -> Option<TileParams> {
    if !matches!(size, "256" | "512") {
        return None;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(z) || !digits(x) || !digits(y) || !digits(color) {
        return None;
    }
    let z = z.parse::<u32>().ok().filter(|&v| v <= MAX_ZOOM)?;
    let side = 1u32 << z;
    let x = x.parse::<u32>().ok().filter(|&v| v < side)?;
    let y = y.parse::<u32>().ok().filter(|&v| v < side)?;
    let color = color.parse::<u8>().ok().filter(|&v| v <= 8)?;
    let opts = options.strip_suffix(".png")?;
    if !matches!(opts, "0_0" | "0_1" | "1_0" | "1_1") {
        return None;
    }
    Some(TileParams { z, x, y, color })
}

fn is_safe_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
}

fn request_host(state: &AppState, headers: &HeaderMap) -> String {
    if let Some(configured) = &state.config.rainviewer_public_host {
        return configured.clone();
    }
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "http" | "https"))
        .unwrap_or_else(|| "http".to_string());
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|h| is_safe_host(h));
    match host {
        Some(h) => format!("{proto}://{h}"),
        None => String::new(),
    }
}

fn build_weather_maps(manifest: &Value, host: String) -> Value {
    let generated = manifest
        .get("updated_at")
        .and_then(Value::as_str)
        .and_then(parse_unix_s)
        .unwrap_or_else(|| Utc::now().timestamp());

    let mut past_map: BTreeMap<i64, Value> = BTreeMap::new();
    for f in layer_frames(manifest, "radar") {
        if let Some(ts) = f
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_unix_s)
        {
            past_map
                .entry(ts)
                .or_insert_with(|| json!({ "time": ts, "path": format!("/v2/radar/past/{ts}") }));
        }
    }

    let mut nowcast_map: BTreeMap<i64, Value> = BTreeMap::new();
    for f in layer_frames(manifest, "nowcast") {
        if let (Some(ts), Some(anchor)) = (
            f.get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_unix_s),
            nowcast_anchor_unix(&f),
        ) {
            nowcast_map.entry(ts).or_insert_with(
                || json!({ "time": ts, "path": format!("/v2/radar/nowcast/{anchor}/{ts}") }),
            );
        }
    }

    let mut sat_map: BTreeMap<i64, Value> = BTreeMap::new();
    for f in layer_frames(manifest, "satellite") {
        if let Some(ts) = f
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_unix_s)
        {
            sat_map.entry(ts).or_insert_with(
                || json!({ "time": ts, "path": format!("/v2/satellite/infrared/{ts}") }),
            );
        }
    }

    json!({
        "version": WEATHER_MAPS_VERSION,
        "generated": generated,
        "host": host,
        "radar": {
            "past": past_map.into_values().collect::<Vec<_>>(),
            "nowcast": nowcast_map.into_values().collect::<Vec<_>>(),
        },
        "satellite": {
            "infrared": sat_map.into_values().collect::<Vec<_>>(),
        },
    })
}

fn png_response(bytes: Bytes, cc: &'static str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/png")),
            (header::CACHE_CONTROL, HeaderValue::from_static(cc)),
            (
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            ),
            (
                header::HeaderName::from_static("x-radarng-tile-size"),
                HeaderValue::from_static("256"),
            ),
        ],
        bytes,
    )
        .into_response()
}

fn record_request(state: &AppState) {
    state
        .metrics
        .counters
        .rainviewer_requests_total
        .fetch_add(1, Ordering::Relaxed);
}

fn record_bytes(state: &AppState, bytes: usize) {
    state
        .metrics
        .counters
        .rainviewer_tile_bytes_total
        .fetch_add(bytes as u64, Ordering::Relaxed);
}

async fn serve_radar_tile(
    state: &AppState,
    layer: &str,
    frame: &FrameEntry,
    params: TileParams,
) -> Response {
    let palette = map_color_scheme(params.color, &frame.palettes);
    let rel = format!(
        "/{layer}/{palette}/{}/{}/{}/{}.png",
        frame.path, params.z, params.x, params.y
    );
    match state.tiles.lookup(&rel, None).await {
        TileLookup::Png { bytes, cc } => {
            record_bytes(state, bytes.len());
            png_response(bytes, cc)
        }
        TileLookup::EmptyInCompletePyramid { cc } => {
            let empty = TRANSPARENT_PNG.clone();
            record_bytes(state, empty.len());
            png_response(empty, if cc.is_empty() { EMPTY_TILE_CC } else { cc })
        }
        TileLookup::NotFound => respond::detail(StatusCode::NOT_FOUND, "Not Found"),
        TileLookup::BadGateway => respond::detail(StatusCode::BAD_GATEWAY, "Bad Gateway"),
    }
}

/// `GET /public/weather-maps.json`.
pub async fn get_weather_maps(State(state): State<AppState>, headers: HeaderMap) -> Response {
    record_request(&state);
    let snap = match cached_manifest(&state).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let host = request_host(&state, &headers);
    let body = respond::encode(&build_weather_maps(&snap.value, host));
    let etag = etag_of(&body);
    let cc = respond::public_max_age_swr(15, 30);
    let inm = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok());
    let mut h = HeaderMap::new();
    h.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"\"")),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    respond::insert_cc(&mut h, &cc);
    if if_none_match_matches(inm, &etag) {
        return (StatusCode::NOT_MODIFIED, h).into_response();
    }
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    (StatusCode::OK, h, body).into_response()
}

/// `GET /v2/radar/past/{ts}/{size}/{z}/{x}/{y}/{color}/{options}`.
pub async fn get_past_tile(
    State(state): State<AppState>,
    Path((ts, size, z, x, y, color, options)): Path<(
        i64,
        String,
        String,
        String,
        String,
        String,
        String,
    )>,
) -> Response {
    record_request(&state);
    let Some(params) = parse_tile_params(&size, &z, &x, &y, &color, &options) else {
        return respond::detail(StatusCode::BAD_REQUEST, "invalid tile parameters");
    };
    let snap = match cached_manifest(&state).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let Some(frame) = resolve_past_frame(&snap.value, ts) else {
        return respond::detail(StatusCode::NOT_FOUND, "frame not found");
    };
    serve_radar_tile(&state, "radar", &frame, params).await
}

type NowcastTilePath = (i64, i64, String, String, String, String, String, String);

/// `GET /v2/radar/nowcast/{anchor}/{ts}/{size}/{z}/{x}/{y}/{color}/{options}`.
pub async fn get_nowcast_tile(
    State(state): State<AppState>,
    Path((anchor, ts, size, z, x, y, color, options)): Path<NowcastTilePath>,
) -> Response {
    record_request(&state);
    let Some(params) = parse_tile_params(&size, &z, &x, &y, &color, &options) else {
        return respond::detail(StatusCode::BAD_REQUEST, "invalid tile parameters");
    };
    let snap = match cached_manifest(&state).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let Some(frame) = resolve_nowcast_frame(&snap.value, anchor, ts) else {
        return respond::detail(StatusCode::NOT_FOUND, "frame not found");
    };
    serve_radar_tile(&state, "nowcast", &frame, params).await
}

/// `GET /v2/satellite/infrared/{ts}/{size}/{z}/{x}/{y}/{color}/{options}`.
pub async fn get_satellite_tile(
    State(state): State<AppState>,
    Path((ts, size, z, x, y, color, options)): Path<(
        i64,
        String,
        String,
        String,
        String,
        String,
        String,
    )>,
) -> Response {
    record_request(&state);
    let Some(params) = parse_tile_params(&size, &z, &x, &y, &color, &options) else {
        return respond::detail(StatusCode::BAD_REQUEST, "invalid tile parameters");
    };
    if params.z > u32::from(crate::satellite::MAX_ZOOM) || state.config.gibs_wmts_base.is_empty() {
        return respond::detail(StatusCode::NOT_FOUND, "satellite tile unavailable");
    }
    let snap = match cached_manifest(&state).await {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let Some(time) = resolve_satellite_frame(&snap.value, ts) else {
        return respond::detail(StatusCode::NOT_FOUND, "frame not found");
    };
    let Some(at) = crate::satellite::parse_time(&time) else {
        return respond::detail(StatusCode::NOT_FOUND, "frame not found");
    };
    if !crate::satellite::time_accepted(at, Utc::now()) {
        return respond::detail(StatusCode::NOT_FOUND, "frame expired");
    }
    let mut resp =
        crate::satellite::serve_tile_for(&state, at, &time, params.z as u8, params.x, params.y)
            .await;
    if resp.status().is_success() {
        let len = resp.body().size_hint().exact().unwrap_or(0) as usize;
        record_bytes(&state, len);
        resp.headers_mut().insert(
            header::HeaderName::from_static("x-radarng-tile-size"),
            HeaderValue::from_static("256"),
        );
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_png_is_valid_256_rgba() {
        let bytes = TRANSPARENT_PNG.as_ref();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let reader = decoder.read_info().expect("decodes");
        assert_eq!(reader.info().width, 256);
        assert_eq!(reader.info().height, 256);
        assert_eq!(reader.info().color_type, png::ColorType::Rgba);
    }

    #[test]
    fn color_scheme_maps_and_falls_back() {
        let all = vec!["classic".into(), "muted".into(), "vivid".into()];
        assert_eq!(map_color_scheme(1, &all), "muted");
        assert_eq!(map_color_scheme(5, &all), "muted");
        assert_eq!(map_color_scheme(3, &all), "vivid");
        assert_eq!(map_color_scheme(7, &all), "vivid");
        assert_eq!(map_color_scheme(8, &all), "vivid");
        assert_eq!(map_color_scheme(2, &all), "classic");
        assert_eq!(map_color_scheme(1, &["classic".into()]), "classic");
    }

    #[test]
    fn tile_param_validation_rejects_bad_inputs() {
        assert!(parse_tile_params("256", "5", "10", "12", "2", "1_1.png").is_some());
        assert!(parse_tile_params("512", "0", "0", "0", "0", "0_0.png").is_some());
        assert!(parse_tile_params("128", "5", "10", "12", "2", "1_1.png").is_none());
        assert!(parse_tile_params("256", "13", "0", "0", "2", "1_1.png").is_none());
        assert!(parse_tile_params("256", "2", "4", "0", "2", "1_1.png").is_none());
        assert!(parse_tile_params("256", "2", "0", "0", "9", "1_1.png").is_none());
        assert!(parse_tile_params("256", "2", "0", "0", "2", "2_0.png").is_none());
        assert!(parse_tile_params("256", "2", "0", "0", "2", "1_1.jpg").is_none());
    }
}
