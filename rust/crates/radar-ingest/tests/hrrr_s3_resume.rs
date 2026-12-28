//! HRRR resume with `RADAR_TILES_READ_S3=1`: a bundle in the object store is a rendered hour.
//! Own test binary because the store is a process-wide `OnceLock`.

mod common;

use radar_core::env::Paths;
use radar_grib::decode::find_message;
use radar_grib::hrrr::HrrrVar;
use radar_ingest::IngestConfig;
use radar_ingest::hrrr::render::{existing_rendered_layers, load_hrrr_palettes, render_layer};

const RUN: &str = "20260715_12";
const VALID: &str = "2026-07-15T13:00:00+00:00";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bundle_in_s3_counts_as_a_rendered_hour() {
    let root = tempfile::tempdir().unwrap();
    let tiles = root.path().join("tiles");
    let s3 = common::start().await;
    // SAFETY: the only test in this binary; the fake server never reads the environment.
    unsafe {
        std::env::set_var("RADAR_S3_ENDPOINT", &s3.base);
        std::env::set_var("RADAR_S3_BUCKET", "radar");
        std::env::set_var("RADAR_S3_ACCESS_KEY_ID", "test");
        std::env::set_var("RADAR_S3_SECRET_ACCESS_KEY", "test");
        std::env::set_var("RADAR_TILES_READ_S3", "1");
        std::env::set_var("TILE_DIR", &tiles);
    }
    let paths = Paths::new(root.path().join("state"), root.path().join("grids"), tiles);
    let mut cfg = IngestConfig::with_roots(paths, root.path().join("work")).unwrap();
    cfg.palettes = vec!["classic".to_string()];
    let palettes = load_hrrr_palettes(&cfg.palettes);
    let grid = find_message(&common::hrrr_grib(), &HrrrVar::Refc.selector())
        .unwrap()
        .unwrap()
        .grid;

    let bucket = s3.bucket.clone();
    tokio::task::spawn_blocking(move || {
        let existing = || existing_rendered_layers(&cfg, &palettes, RUN, VALID);
        assert!(!existing().iter().any(|l| l == "radar-hrrr"));

        // Every bundle is now in the store, as after the tick that rendered the hour.
        bucket.lock().unwrap().head_all = true;
        assert!(existing().iter().any(|l| l == "radar-hrrr"));
        // The render finds the bundle and renders nothing; the layer still counts as rendered.
        let rendered = render_layer(
            &cfg,
            "radar-hrrr",
            RUN,
            VALID,
            &grid,
            &palettes,
            "reflectivity",
            false,
        )
        .unwrap();
        assert!(rendered);
        // Only the packed slot is written again, not the tile bundle.
        let requests = bucket.lock().unwrap().requests.clone();
        assert!(
            !requests
                .iter()
                .any(|r| r.starts_with("PUT /radar/tiles/radar-hrrr/")),
            "{requests:?}"
        );
    })
    .await
    .unwrap();
}
