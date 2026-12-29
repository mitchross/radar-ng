//! `GET /api/climate/tornado-tracks`: historical US tornado tracks (1950–2025) from NOAA/NWS SPC.
//!
//! The data is `assets/tornado-tracks.bin.gz`, built once by `rust/scripts/build-tornado-history.py`
//! from the public-domain SPC WCM CSV (`1950-2025_actual_tornadoes.csv`). Records are sorted ascending
//! by `(ef, yr, mo, dy, slat_e4, slon_e4)` so stronger tracks draw on top of weaker ones, and
//! truncation keeps the last `limit` matches (strongest/newest).

use std::io::Read;
use std::sync::LazyLock;

use axum::http::{StatusCode, Uri};
use axum::response::Response;
use flate2::read::GzDecoder;
use serde_json::{Value, json};

use crate::params::{Issues, query_param};
use crate::respond;

const ASSET: &[u8] = include_bytes!("../assets/tornado-tracks.bin.gz");
const MAGIC: &[u8; 8] = b"TORN1\0\0\0";
const RECORD_LEN: usize = 31;
const SOURCE: &str = "NOAA/NWS Storm Prediction Center (1950–2025)";
/// The embedded archive is static; cache aggressively.
const MAX_AGE_S: u64 = 86_400;
const DEFAULT_LIMIT: usize = 8_000;
const MAX_LIMIT: usize = 15_000;
const MIN_YEAR: i64 = 1950;
const MAX_YEAR: i64 = 2030;

#[derive(Debug, Clone, PartialEq)]
struct TornadoTrack {
    yr: u16,
    mo: u8,
    dy: u8,
    ef: i8,
    st: [u8; 2],
    slat: f64,
    slon: f64,
    elat: f64,
    elon: f64,
    len_mi: f64,
    wid_yd: u16,
    inj: u16,
    fat: u16,
}

static TRACKS: LazyLock<Vec<TornadoTrack>> = LazyLock::new(|| decode_asset(ASSET));

fn decode_asset(bytes: &[u8]) -> Vec<TornadoTrack> {
    let mut decoder = GzDecoder::new(bytes);
    let mut raw = Vec::new();
    decoder
        .read_to_end(&mut raw)
        .expect("embedded tornado-tracks asset decompresses");
    assert!(
        raw.len() >= MAGIC.len() && &raw[..MAGIC.len()] == MAGIC,
        "embedded tornado-tracks asset magic mismatch"
    );
    let body = &raw[MAGIC.len()..];
    let (chunks, remainder) = body.as_chunks::<RECORD_LEN>();
    assert!(
        remainder.is_empty(),
        "embedded tornado-tracks record length mismatch"
    );
    chunks
        .iter()
        .map(|c| {
            let yr = u16::from_le_bytes([c[0], c[1]]);
            let mo = c[2];
            let dy = c[3];
            let ef = c[4] as i8;
            let st = [c[5], c[6]];
            let slat = f64::from(i32::from_le_bytes([c[7], c[8], c[9], c[10]])) / 10_000.0;
            let slon = f64::from(i32::from_le_bytes([c[11], c[12], c[13], c[14]])) / 10_000.0;
            let elat = f64::from(i32::from_le_bytes([c[15], c[16], c[17], c[18]])) / 10_000.0;
            let elon = f64::from(i32::from_le_bytes([c[19], c[20], c[21], c[22]])) / 10_000.0;
            let len_mi = f64::from(u16::from_le_bytes([c[23], c[24]])) / 100.0;
            let wid_yd = u16::from_le_bytes([c[25], c[26]]);
            let inj = u16::from_le_bytes([c[27], c[28]]);
            let fat = u16::from_le_bytes([c[29], c[30]]);
            TornadoTrack {
                yr,
                mo,
                dy,
                ef,
                st,
                slat,
                slon,
                elat,
                elon,
                len_mi,
                wid_yd,
                inj,
                fat,
            }
        })
        .collect()
}

fn parse_bbox(raw: &str) -> Option<[f64; 4]> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let vals: Vec<f64> = parts
        .iter()
        .map(|p| p.trim().parse::<f64>().ok())
        .collect::<Option<Vec<f64>>>()?;
    let [west, south, east, north] = [vals[0], vals[1], vals[2], vals[3]];
    if ![west, south, east, north].iter().all(|v| v.is_finite()) {
        return None;
    }
    if !(-180.0..=180.0).contains(&west)
        || !(-180.0..=180.0).contains(&east)
        || !(-90.0..=90.0).contains(&south)
        || !(-90.0..=90.0).contains(&north)
    {
        return None;
    }
    if west > east || south > north {
        return None;
    }
    Some([west, south, east, north])
}

fn parse_i64_in(
    issues: &mut Issues,
    name: &'static str,
    raw: Option<&str>,
    min: i64,
    max: i64,
) -> Option<i64> {
    let text = raw?;
    match text.trim().parse::<i64>() {
        Ok(v) if (min..=max).contains(&v) => Some(v),
        Ok(v) => {
            issues.push(respond::issue(
                "value_error",
                &["query", name],
                &format!("must be between {min} and {max}"),
                json!(v),
            ));
            None
        }
        Err(_) => {
            issues.push(respond::issue(
                "int_parsing",
                &["query", name],
                "must be a valid integer",
                json!(text),
            ));
            None
        }
    }
}

fn track_overlaps(t: &TornadoTrack, bbox: [f64; 4]) -> bool {
    let [west, south, east, north] = bbox;
    let min_lon = t.slon.min(t.elon);
    let max_lon = t.slon.max(t.elon);
    let min_lat = t.slat.min(t.elat);
    let max_lat = t.slat.max(t.elat);
    max_lon >= west && min_lon <= east && max_lat >= south && min_lat <= north
}

fn query_tracks(
    bbox: Option<[f64; 4]>,
    min_ef: i8,
    year_from: Option<u16>,
    year_to: Option<u16>,
    limit: usize,
) -> Value {
    let matched: Vec<&TornadoTrack> = TRACKS
        .iter()
        .filter(|t| t.ef >= min_ef)
        .filter(|t| year_from.is_none_or(|y| t.yr >= y))
        .filter(|t| year_to.is_none_or(|y| t.yr <= y))
        .filter(|t| bbox.is_none_or(|b| track_overlaps(t, b)))
        .collect();
    let total_matched = matched.len();
    let truncated = total_matched > limit;
    // TRACKS is sorted ascending by (ef, yr, mo, dy), so keeping the tail retains the strongest
    // and newest tornadoes while still drawing EF4/EF5 last (on top).
    let start = total_matched.saturating_sub(limit);
    let features: Vec<Value> = matched[start..]
        .iter()
        .map(|t| {
            let is_line = (t.slat - t.elat).abs() > 1e-6 || (t.slon - t.elon).abs() > 1e-6;
            let geometry = if is_line {
                json!({
                    "type": "LineString",
                    "coordinates": [[t.slon, t.slat], [t.elon, t.elat]],
                })
            } else {
                json!({
                    "type": "Point",
                    "coordinates": [t.slon, t.slat],
                })
            };
            let st = std::str::from_utf8(&t.st).unwrap_or("").trim();
            json!({
                "type": "Feature",
                "geometry": geometry,
                "properties": {
                    "d": format!("{:04}-{:02}-{:02}", t.yr, t.mo, t.dy),
                    "y": t.yr,
                    "ef": t.ef,
                    "st": st,
                    "len": t.len_mi,
                    "wid": t.wid_yd,
                    "inj": t.inj,
                    "fat": t.fat,
                },
            })
        })
        .collect();

    json!({
        "type": "FeatureCollection",
        "source": SOURCE,
        "total_matched": total_matched,
        "truncated": truncated,
        "features": features,
    })
}

/// `GET /api/climate/tornado-tracks[?bbox=w,s,e,n&min_ef=-1..5&year_from=1950&year_to=2030&limit=1..15000]`.
pub async fn get_tornado_tracks(uri: Uri) -> Response {
    let raw = uri.query();
    let mut issues = Issues::new();

    let bbox = match query_param(raw, "bbox") {
        None => None,
        Some(text) => match parse_bbox(&text) {
            Some(b) => Some(b),
            None => {
                issues.push(respond::issue(
                    "value_error",
                    &["query", "bbox"],
                    "must be west,south,east,north within valid lon/lat bounds",
                    json!(text),
                ));
                None
            }
        },
    };
    let min_ef = parse_i64_in(
        &mut issues,
        "min_ef",
        query_param(raw, "min_ef").as_deref(),
        -1,
        5,
    )
    .unwrap_or(-1) as i8;
    let year_from = parse_i64_in(
        &mut issues,
        "year_from",
        query_param(raw, "year_from").as_deref(),
        MIN_YEAR,
        MAX_YEAR,
    )
    .map(|v| v as u16);
    let year_to = parse_i64_in(
        &mut issues,
        "year_to",
        query_param(raw, "year_to").as_deref(),
        MIN_YEAR,
        MAX_YEAR,
    )
    .map(|v| v as u16);
    if let (Some(a), Some(b)) = (year_from, year_to)
        && a > b
    {
        issues.push(respond::issue(
            "value_error",
            &["query", "year_from"],
            "must be less than or equal to year_to",
            json!(a),
        ));
    }
    let limit = parse_i64_in(
        &mut issues,
        "limit",
        query_param(raw, "limit").as_deref(),
        1,
        MAX_LIMIT as i64,
    )
    .unwrap_or(DEFAULT_LIMIT as i64) as usize;

    if let Err(resp) = issues.finish() {
        return resp;
    }

    let body = query_tracks(bbox, min_ef, year_from, year_to, limit);
    respond::json(
        StatusCode::OK,
        &body,
        Some(&respond::public_max_age(MAX_AGE_S)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_loads_expected_counts_and_is_sorted_by_ef() {
        assert!(TRACKS.len() > 70_000, "got {}", TRACKS.len());
        let ef5 = TRACKS.iter().filter(|t| t.ef == 5).count();
        assert_eq!(ef5, 60);
        let mi = TRACKS.iter().filter(|t| &t.st == b"MI").count();
        assert!(mi > 1_000, "got {mi}");
        assert!(TRACKS.windows(2).all(|w| w[0].ef <= w[1].ef));
    }

    #[test]
    fn michigan_bbox_returns_tracks_without_truncation() {
        let fc = query_tracks(
            Some([-90.5, 41.6, -82.1, 48.3]),
            -1,
            None,
            None,
            DEFAULT_LIMIT,
        );
        assert_eq!(fc["type"], "FeatureCollection");
        assert_eq!(fc["truncated"], false);
        assert!(fc["total_matched"].as_u64().unwrap() > 1_000);
        assert_eq!(
            fc["features"].as_array().unwrap().len(),
            fc["total_matched"].as_u64().unwrap() as usize
        );
    }

    #[test]
    fn min_ef_and_truncation_preserve_strongest_on_top() {
        let strong = query_tracks(None, 4, None, None, DEFAULT_LIMIT);
        let features = strong["features"].as_array().unwrap();
        assert!(!features.is_empty());
        assert!(
            features
                .iter()
                .all(|f| f["properties"]["ef"].as_i64().unwrap() >= 4)
        );

        let capped = query_tracks(None, -1, None, None, 50);
        assert_eq!(capped["truncated"], true);
        let list = capped["features"].as_array().unwrap();
        assert_eq!(list.len(), 50);
        assert!(
            list.iter()
                .all(|f| f["properties"]["ef"].as_i64().unwrap() == 5)
        );
        assert_eq!(
            list.last().unwrap()["properties"]["ef"].as_i64().unwrap(),
            5
        );
    }

    #[test]
    fn parse_bbox_rejects_invalid_bounds() {
        assert!(parse_bbox("-90,40,-80,45").is_some());
        assert!(parse_bbox("-80,40,-90,45").is_none());
        assert!(parse_bbox("-90,45,-80,40").is_none());
        assert!(parse_bbox("-190,40,-80,45").is_none());
        assert!(parse_bbox("bad").is_none());
    }
}
