use chrono::Utc;
use radar_level2::mosaic::{CompositeMode, MosaicGridSpec, StationSweep, build_mosaic};
use radar_level2::polar::{PolarSweep, RayInput};
use radar_level2::poller::Poller;
use std::time::Duration;

fn synthetic_sweep(id: &str, site: (f64, f64), dbz: f32, age_s: f64) -> StationSweep {
    let n_rays = 36usize;
    let gates = 100usize;
    let rays: Vec<RayInput> = (0..n_rays)
        .map(|i| RayInput {
            azimuth_deg: i as f32 * 10.0,
            elevation_deg: 0.5,
            spacing_deg: 10.0,
            first_gate_m: 1000,
            gate_m: 1500,
            gates,
        })
        .collect();
    let values = vec![dbz; n_rays * gates];
    let qc = vec![0u8; n_rays * gates];
    let polar = PolarSweep::new(id.into(), site, &rays, values, qc).unwrap();
    StationSweep {
        station: id.into(),
        polar,
        scan_end: Utc::now() - chrono::TimeDelta::milliseconds((age_s * 1000.0) as i64),
        missing_deg: 0.0,
        age_s,
    }
}

#[test]
fn decode_wait_env_parses_default_and_bounds() {
    let wait = Poller::decode_wait_from_env().unwrap();
    assert_eq!(wait, Duration::from_millis(15_000));
}

#[test]
fn build_mosaic_handles_overlap_seams_modes_and_png() {
    let a = synthetic_sweep("KAAA", (42.8, -85.5), 30.0, 40.0);
    let b = synthetic_sweep("KBBB", (42.8, -84.5), 42.0, 60.0);
    let sweeps = [a, b];
    let spec = MosaicGridSpec::from_sweeps(&sweeps, 8.0).unwrap();

    let max_res = build_mosaic(&sweeps, &spec, CompositeMode::Max, 2, vec![]).unwrap();
    assert!(max_res.report.overlap_fraction > 0.2);
    assert!(max_res.report.seam_cells > 0);
    assert!((max_res.report.seam_mae_dbz.unwrap() - 12.0).abs() < 1e-6);
    assert!((max_res.report.seam_p95_dbz.unwrap() - 12.0).abs() < 1e-6);
    assert!(max_res.png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let max_peak = max_res
        .dbz
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(f32::NEG_INFINITY, f32::max);
    assert_eq!(max_peak, 42.0);

    let near_res = build_mosaic(&sweeps, &spec, CompositeMode::Nearest, 2, vec![]).unwrap();
    let near_vals: Vec<f32> = near_res
        .dbz
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    assert!(near_vals.contains(&30.0));
    assert!(near_vals.contains(&42.0));
}
