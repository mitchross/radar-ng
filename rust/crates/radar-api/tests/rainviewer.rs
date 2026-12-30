use std::fs;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::DateTime;
use http_body_util::BodyExt;
use radar_api::{AppState, Config, router};
use serde_json::{Value, json};
use tower::ServiceExt;

fn write_manifest(dir: &std::path::Path, value: &Value) {
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(value).unwrap(),
    )
    .unwrap();
}

fn sample_manifest() -> (Value, i64, i64, i64) {
    let past_iso = "2026-12-30T06:40:00+00:00";
    let anchor_iso = "2026-12-30T06:40:00+00:00";
    let fc_iso = "2026-12-30T07:00:00+00:00";
    let sat_iso = "2026-12-30T06:30:00Z";
    let past_ts = DateTime::parse_from_rfc3339(past_iso).unwrap().timestamp();
    let fc_ts = DateTime::parse_from_rfc3339(fc_iso).unwrap().timestamp();
    let sat_ts = DateTime::parse_from_rfc3339(sat_iso).unwrap().timestamp();
    let doc = json!({
        "schema_version": 2,
        "updated_at": past_iso,
        "layers": {
            "radar": {
                "frames": [{
                    "timestamp": past_iso,
                    "path": past_iso,
                    "palettes": ["classic", "muted", "vivid"],
                    "kind": "observation"
                }]
            },
            "nowcast": {
                "frames": [{
                    "timestamp": fc_iso,
                    "path": format!("runs/{anchor_iso}/{fc_iso}"),
                    "issued_at": anchor_iso,
                    "palettes": ["classic", "muted", "vivid"],
                    "kind": "nowcast"
                }]
            },
            "satellite": {
                "frames": [{
                    "timestamp": sat_iso,
                    "path": sat_iso,
                    "palettes": [],
                    "kind": "observation"
                }]
            }
        }
    });
    (doc, past_ts, fc_ts, sat_ts)
}

fn make_app(dir: &std::path::Path, public_host: Option<&str>) -> axum::Router {
    let state_dir = dir.join("state");
    let grid_dir = dir.join("grids");
    let tile_dir = dir.join("tiles");
    fs::create_dir_all(&state_dir).unwrap();
    fs::create_dir_all(&grid_dir).unwrap();
    fs::create_dir_all(&tile_dir).unwrap();
    let mut cfg = Config::defaults_for(state_dir, grid_dir, tile_dir);
    cfg.gibs_wmts_base = String::new();
    cfg.rainviewer_public_host = public_host.map(str::to_owned);
    router(AppState::new(cfg).unwrap())
}

#[tokio::test]
async fn weather_maps_shape_host_derivation_and_etag() {
    let tmp = tempfile::tempdir().unwrap();
    let (doc, past_ts, fc_ts, _) = sample_manifest();
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&state_dir).unwrap();
    write_manifest(&state_dir, &doc);

    let app = make_app(tmp.path(), None);
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/public/weather-maps.json")
                .header("x-forwarded-proto", "https")
                .header("x-forwarded-host", "radar.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let etag = resp.headers()[header::ETAG].to_str().unwrap().to_owned();
    assert_eq!(resp.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["version"], "2.0");
    assert_eq!(json["generated"], past_ts);
    assert_eq!(json["host"], "https://radar.example.com");
    assert_eq!(json["radar"]["past"][0]["time"], past_ts);
    assert_eq!(
        json["radar"]["past"][0]["path"],
        format!("/v2/radar/past/{past_ts}")
    );
    assert_eq!(json["radar"]["nowcast"][0]["time"], fc_ts);
    assert_eq!(
        json["radar"]["nowcast"][0]["path"],
        format!("/v2/radar/nowcast/{past_ts}/{fc_ts}")
    );

    let not_mod = app
        .oneshot(
            Request::builder()
                .uri("/public/weather-maps.json")
                .header("x-forwarded-proto", "https")
                .header("x-forwarded-host", "radar.example.com")
                .header(header::IF_NONE_MATCH, etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);

    let configured = make_app(tmp.path(), Some("https://cdn.example.org"));
    let resp = configured
        .oneshot(
            Request::builder()
                .uri("/public/weather-maps.json")
                .header(header::HOST, "ignored.local")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["host"], "https://cdn.example.org");
}

#[tokio::test]
async fn tiles_palettes_empty_png_validation_and_metrics() {
    let tmp = tempfile::tempdir().unwrap();
    let (doc, past_ts, fc_ts, _) = sample_manifest();
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&state_dir).unwrap();
    write_manifest(&state_dir, &doc);

    let past_dir = tmp
        .path()
        .join("tiles/radar/muted/2026-12-30T06:40:00+00:00");
    fs::create_dir_all(past_dir.join("2/1")).unwrap();
    let sentinel = b"\x89PNG\r\n\x1a\npast-muted-tile".to_vec();
    fs::write(past_dir.join("2/1/2.png"), &sentinel).unwrap();
    fs::write(past_dir.join(".render-complete-v2.json"), "{}").unwrap();

    let fc_dir = tmp
        .path()
        .join("tiles/nowcast/vivid/runs/2026-12-30T06:40:00+00:00/2026-12-30T07:00:00+00:00");
    fs::create_dir_all(fc_dir.join("2/1")).unwrap();
    let fc_sentinel = b"\x89PNG\r\n\x1a\nnowcast-vivid-tile".to_vec();
    fs::write(fc_dir.join("2/1/2.png"), &fc_sentinel).unwrap();

    let app = make_app(tmp.path(), None);

    // Past tile with color=1 -> muted palette, size=512 accepted with X-RadarNG-Tile-Size: 256.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v2/radar/past/{past_ts}/512/2/1/2/1/1_1.png"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["x-radarng-tile-size"], "256");
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], sentinel.as_slice());

    // Empty tile in a complete pyramid returns HTTP 200 valid transparent PNG.
    let empty_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v2/radar/past/{past_ts}/256/2/0/0/1/1_0.png"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(empty_resp.status(), StatusCode::OK);
    assert_eq!(empty_resp.headers()[header::CONTENT_TYPE], "image/png");
    let empty_body = empty_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(empty_body.starts_with(b"\x89PNG\r\n\x1a\n"));

    // Nowcast tile with color=3 -> vivid palette.
    let fc_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/v2/radar/nowcast/{past_ts}/{fc_ts}/256/2/1/2/3/0_0.png"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fc_resp.status(), StatusCode::OK);
    let fc_body = fc_resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&fc_body[..], fc_sentinel.as_slice());

    // Invalid params -> 400.
    let bad = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v2/radar/past/{past_ts}/999/2/1/2/1/1_1.png"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // Missing timestamp -> 404.
    let miss = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v2/radar/past/1700000000/256/2/1/2/1/1_1.png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(miss.status(), StatusCode::NOT_FOUND);

    // Metrics show RainViewer requests and tile bytes.
    let metrics = app
        .oneshot(
            Request::builder()
                .uri("/api/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let text = String::from_utf8(
        metrics
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(text.contains("radar_ng_rainviewer_requests_total 5\n"));
    let expected_bytes = sentinel.len() + empty_body.len() + fc_sentinel.len();
    assert!(text.contains(&format!(
        "radar_ng_rainviewer_tile_bytes_total {expected_bytes}\n"
    )));
}
