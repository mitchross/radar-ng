//! Replays with `RADAR_TILES_READ_S3=1`: publish uploads to the object store and the API serves
//! from it with no local replay tree. Own test binary because the store is a process-wide `OnceLock`.

use axum::{Router, body::Body, http::Request, http::StatusCode};
use http_body_util::BodyExt;
use radar_api::{AppState, Config, router};
use radar_replay::{case, publish, quota, remote, testkit};
use serde_json::{Value, json};
use std::fs;
use tower::ServiceExt;

const BUCKET: &str = "radar";

async fn get(app: &Router, url: &str) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, body.to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publish_uploads_to_s3_and_the_api_reads_only_from_s3() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let tiles = root.join("tiles");
    let (endpoint, objects) = testkit::mock_s3(BUCKET);
    // SAFETY: the only test in this binary; the mock server threads never read the environment.
    unsafe {
        std::env::set_var("RADAR_S3_ENDPOINT", &endpoint);
        std::env::set_var("RADAR_S3_BUCKET", BUCKET);
        std::env::set_var("RADAR_S3_ACCESS_KEY_ID", "test");
        std::env::set_var("RADAR_S3_SECRET_ACCESS_KEY", "test");
        std::env::set_var("RADAR_S3_PREFIX", "core");
        std::env::set_var("RADAR_TILES_READ_S3", "1");
        std::env::set_var("TILE_DIR", &tiles);
    }
    let store = remote::store().unwrap();
    let key = "conditional-race";
    let (a, b) = tokio::join!(
        store.put_immutable(key, b"one", "text/plain"),
        store.put_immutable(key, b"two", "text/plain")
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let winner = if a.is_ok() { b"one" } else { b"two" };
    assert_eq!(store.get(key).await.unwrap().unwrap(), winner.to_vec());
    store
        .put_immutable(key, winner, "text/plain")
        .await
        .unwrap();
    objects.lock().unwrap().remove("core/conditional-race");

    let case = case::find("greenfield-2024").unwrap();
    testkit::synthetic_revision(&tiles, case, "full-1", 3).unwrap();
    let warnings = testkit::warnings_json(case);
    let warnings_file = root.join("warnings.geojson");
    fs::write(&warnings_file, &warnings).unwrap();
    let options = publish::Options {
        case_id: case.id.into(),
        revision: "full-1".into(),
        warnings: warnings_file.clone(),
        tile_root: tiles.clone(),
        published_revision: None,
    };
    let mut config = Config::defaults_for(root.join("state"), root.join("grid"), tiles.clone());
    config.rate_limit_burst = 100_000.;
    config.gibs_wmts_base = String::new();
    let app = router(AppState::new(config).unwrap());

    // A finished private import on local disk is not in the object store, so nothing is listed.
    let (_, body) = get(&app, "/api/replays").await;
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["cases"],
        json!([])
    );

    let report = publish::run_any_for_tests(options.clone()).await.unwrap();
    assert_eq!(report["created"], true, "{report}");
    let keys: Vec<String> = objects.lock().unwrap().keys().cloned().collect();
    let base = "core/replays/greenfield-2024/full-1-public/";
    for want in [
        format!("{base}revision.json"),
        format!("{base}manifest.json"),
        format!("{base}warnings.geojson"),
        "core/replays/published/greenfield-2024/full-1-public.json".into(),
    ] {
        assert!(keys.contains(&want), "missing {want}");
    }
    assert!(
        keys.iter()
            .any(|k| k.starts_with(base) && k.ends_with(".png"))
    );
    assert!(
        !keys
            .iter()
            .any(|k| k.contains("/full-1/") || k.contains("/.")),
        "private revisions and dotfiles stay local: {keys:?}"
    );
    assert_eq!(
        report["s3"]["objects"].as_u64().unwrap() as usize,
        keys.len() - 1
    );

    // An upload interrupted before the marker resumes on the same command.
    {
        let mut map = objects.lock().unwrap();
        map.remove("core/replays/published/greenfield-2024/full-1-public.json");
        map.remove(&format!("{base}revision.json"));
        let tile = keys.iter().find(|k| k.ends_with(".png")).unwrap();
        map.remove(tile);
    }
    let resumed = publish::run_any_for_tests(options.clone()).await.unwrap();
    assert_eq!(resumed["created"], true, "{resumed}");
    assert_eq!(
        objects.lock().unwrap().keys().cloned().collect::<Vec<_>>(),
        keys
    );

    // The quota counts what is in the bucket.
    assert!(quota::check(&tiles, 1).is_ok());
    let err = quota::check(&tiles, quota::REPLAY_QUOTA_BYTES).unwrap_err();
    assert!(err.to_string().contains("object store"), "{err}");

    // A fresh pod: no local replay tree at all.
    fs::remove_dir_all(tiles.join("replays")).unwrap();
    let (status, body) = get(&app, "/api/replays").await;
    assert_eq!(status, StatusCode::OK);
    let catalogue: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        catalogue["cases"].as_array().unwrap().len(),
        1,
        "{catalogue}"
    );
    let entry = &catalogue["cases"][0];
    assert_eq!(entry["revision"], "full-1-public");
    let (status, body) = get(&app, entry["manifest_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    let manifest: Value = serde_json::from_slice(&body).unwrap();
    let (status, body) = get(&app, entry["warnings_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, warnings);
    let frame = manifest["layers"]["radar"]["frames"][0]["path"]
        .as_str()
        .unwrap();
    let (z, x, y) = radar_replay::plan::case_tiles(&case.bounds, &[4])[0];
    let url = manifest["tile_url_template"]
        .as_str()
        .unwrap()
        .replace("{layer}", "radar")
        .replace("{palette}", "classic")
        .replace("{path}", frame)
        .replace("{z}", &z.to_string())
        .replace("{x}", &x.to_string())
        .replace("{y}", &y.to_string());
    let (status, body) = get(&app, &url).await;
    assert_eq!(status, StatusCode::OK, "{url}");
    assert_eq!(&body[..4], b"\x89PNG");
    for hidden in [
        "/api/replays/greenfield-2024/full-1/manifest.json",
        "/tiles/replays/greenfield-2024/full-1-public/revision.json",
        "/api/replays/greenfield-2024/full-1-public/../full-1/manifest.json",
    ] {
        assert_eq!(get(&app, hidden).await.0, StatusCode::NOT_FOUND, "{hidden}");
    }

    // A store outage is a 503, not an empty catalogue or a 404.
    objects
        .lock()
        .unwrap()
        .insert(testkit::MOCK_FAIL_KEY.into(), Vec::new());
    assert_eq!(
        get(&app, "/api/replays").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        get(&app, entry["manifest_url"].as_str().unwrap()).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    objects.lock().unwrap().remove(testkit::MOCK_FAIL_KEY);

    // An oversized tile object in the bucket is refused, not buffered and served.
    let tile_key = format!(
        "core/replays/greenfield-2024/full-1-public/tiles/radar/classic/{frame}/{z}/{x}/{y}.png"
    );
    let original = objects
        .lock()
        .unwrap()
        .insert(tile_key.clone(), vec![0; 1024 * 1024 + 1])
        .unwrap();
    assert_eq!(get(&app, &url).await.0, StatusCode::NOT_FOUND);
    objects.lock().unwrap().insert(tile_key, original);

    // Rollback is deleting the marker: every route stops serving the revision.
    let marker = "core/replays/published/greenfield-2024/full-1-public.json";
    let saved = objects.lock().unwrap().remove(marker).unwrap();
    let (_, body) = get(&app, "/api/replays").await;
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["cases"],
        json!([])
    );
    assert_eq!(
        get(&app, entry["manifest_url"].as_str().unwrap()).await.0,
        StatusCode::NOT_FOUND
    );
    objects.lock().unwrap().insert(marker.into(), saved);

    // Re-running needs no local files and changes nothing; different warnings are refused.
    let again = publish::run_any_for_tests(options.clone()).await.unwrap();
    assert_eq!(again["created"], false, "{again}");
    fs::write(
        &warnings_file,
        testkit::warnings_json_with(case, "different bulletin text"),
    )
    .unwrap();
    let err = publish::run_any_for_tests(options).await.unwrap_err();
    assert!(err.to_string().contains("immutable"), "{err}");
    assert_eq!(
        objects.lock().unwrap().keys().cloned().collect::<Vec<_>>(),
        keys
    );
}
